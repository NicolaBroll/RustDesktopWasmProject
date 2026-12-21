# Git client: step-by-step roadmap

Architecture in [ARCHITECTURE-git.md](ARCHITECTURE-git.md) and, per function, in [git/](git/). Each step is small, closes with
a green `cargo xtask ci` and leaves the project working. The **Goal** field can be used as is
as the goal of a session; **Done when** says how to verify it. The `§` references point to sections of the architecture.

Rules that apply to every step:

- Work only on the indicated crates; if others need touching, say so first.
- New dependencies go in the `[workspace.dependencies]` of the root `Cargo.toml`, checking the
  current version.
- Update the step's checkbox in this file when it is finished.
- Steps that write to the user's repo (from S18 on) go through `safety-reviewer` before
  delivery.
- Delivery of every step: green `cargo xtask ci` locally, pull request to `dev` and squash
  merge **only after the GitHub checks are green** (`gh pr checks <n> --watch`: `ci` and the git
  2.30 / latest jobs, which `cargo xtask ci` alone does not cover). The next step restarts from the updated `dev`; `dev` will go into `master` with a pull
  request.
- **Desktop only** (decision of 2026-10-24, S31d): the wasm app (`project-web`) has been removed;
  it only served as a demo on the `MemoryBackend` and as a test bench with Playwright. The UI is
  explored on the desktop app on Xvfb (`make demo-repo`, `make desktop-start`, `xdotool`; see
  `AGENTS.md`, "Seeing the app"). Steps marked done before S31d may mention the web version: it no
  longer exists.

## Phase 0 — Preparation

### S00 — CI on the main branch
- [x] **Agent:** `git-engine`
- **Goal:** the `.github/workflows/ci.yml` workflow listens to pushes on `main`, but the repo's
  main branch is `master`. Make it run on pushes to `master`.
- **Done when:** the `push` trigger of `ci.yml` names `master`.

## Phase 1 — Reading a repo

### S01 — Git types in the domain
- [x] **Agent:** `git-domain`
- **Goal:** add to `crates/domain` a `git` module with `Oid` (hexadecimal parsing,
  `Display`, `serde` as a string), `Signature`, `Commit`, `RefKind`, `RefInfo`, `Upstream`,
  `Head`. The "list of entries" example stays as it is.
- **Done when:** tests on parsing valid and invalid `Oid`s and JSON round-trip; CI green.

### S02 — Log parser
- [x] **Agent:** `git-domain`
- **Goal:** pure function `parse_log(&[u8]) -> Result<Vec<Commit>, DomainError>` for the
  fixed-field `-z` format described in §3, plus the constant with the `--format` string.
- **Done when:** tests with output captured from a real repo (merge commit, root commit,
  empty body, multi-line body, non-UTF-8 author); CI green.

### S03 — Status parser
- [x] **Agent:** `git-domain`
- **Goal:** `Status`, `StatusEntry`, `Operation` and `parse_status(&[u8])` for
  `git status --porcelain=v2 -z --branch --untracked-files=all`.
- **Done when:** tests on modified, staged, renamed, untracked, conflicted files,
  detached HEAD, branch without upstream, ahead/behind; CI green.

### S04 — Ref parser
- [x] **Agent:** `git-domain`
- **Goal:** `git for-each-ref` format (constant) and `parse_refs(&[u8])` for local branches,
  remotes, tags and stash, with upstream and ahead/behind.
- **Done when:** tests with captured output; CI green.

### S05 — Backend trait and `MemoryBackend`
- [x] **Agent:** `git-engine`
- **Goal:** in `crates/engine` the `GitBackend` trait (read-only: `head`, `refs`, `log`,
  `status`) and `RepoOpener`, plus `MemoryBackend` with a sample repo constructor (a
  dozen commits with two branches and a merge).
- **Done when:** tests that read the sample repo from the `MemoryBackend`; CI green.

### S06 — `project-git` crate with read-only `CliBackend`
- [x] **Agent:** `git-engine`
- **Goal:** new crate `crates/git` (`project-git`, L6, declared in
  `xtask/src/layers.rs`) with `CliBackend` and `CliOpener` implementing the S05 traits by running
  `git` according to the rules of §5 and using the S02–S04 parsers. Minimum version check.
- **Done when:** integration tests on a temporary repo created by the test (see §9);
  `cargo xtask layers` passes; CI green.

### S07 — Helpers for test scenarios
- [x] **Agent:** `git-scenarios`
- **Goal:** in `crates/git/tests/common/` a helper that creates temporary repos in a
  deterministic environment (§9) with functions like `commit_file`, `branch`, `merge`, `conflict`. Rewrite
  the S06 tests with the helper.
- **Done when:** the tests use the helper and pass twice in a row with the same result;
  CI green.

### S08 — Repo session and read commands
- [x] **Agent:** `git-engine`
- **Goal:** `Session` holds the open backend and the injected `RepoOpener`. Commands
  `repo.open`, `repo.status`, `repo.refs`, `repo.log` (paginated). Remove the "list of
  entries" example (`Document`, `item.*`, `document.*`): it is an intended change of the catalog, to be noted in the
  commit. Update UI and apps just enough for them to compile (the UI shows a temporary
  message).
- **Done when:** command tests on the `MemoryBackend`; `project-cli commands` shows the new
  catalog; CI green.

### S09 — CLI and MCP on the repo
- [x] **Agent:** `git-engine`
- **Goal:** `project-cli --repo <path> run --cmd repo.status` and `eval` use
  `CliOpener`; `mcp --root <dir>` opens the repo at the root and confines paths there.
  Replace `open_document`/`save_document` with `open_repo`. Update README and `AGENTS.md`.
- **Done when:** end-to-end tests in `apps/project-cli/tests` on a temporary repo; CI green.

## Phase 2 — Seeing

### S10 — Background work
- [x] **Agent:** `egui-ui`
- **Goal:** `Platform::spawn` (§6) with a thread implementation on desktop and immediate
  execution on the web. In the UI, an executor that sends commands to the shared session and receives
  the results from a channel, with a visible "in progress" state.
- **Done when:** engine or UI test with a slow fake command; the UI stays responsive;
  CI green.

### S11 — Main layout
- [x] **Agent:** `egui-ui`
- **Goal:** top bar, left column with the refs, commit list in the center (without
  graph), details panel on the right (§8). Desktop: opening a repo with the folder dialog.
  Web: `MemoryBackend` with the sample repo.
- **Done when:** `make run` opens a real repo and shows branches and commits; screenshot of the web
  build with Playwright; CI green.

### S12 — Virtualized commit list
- [x] **Agent:** `egui-ui`
- **Goal:** `ScrollArea::show_rows` with page-by-page loading of `repo.log` while
  scrolling; selection with mouse and keyboard.
- **Done when:** a repo with at least 50,000 commits scrolls smoothly (manual check, noted in the
  commit); CI green.

### S13 — Graph lanes
- [x] **Agent:** `git-domain`
- **Goal:** lane algorithm (§3) as a pure function, with property tests
  (`proptest`) on the invariants and fixed cases (linear, branch, merge, octopus merge, several roots).
- **Done when:** tests pass; CI green.

### S14 — Drawing the graph
- [x] **Agent:** `egui-ui`
- **Goal:** draw lanes and edges next to the commit list, with one color per lane
  and the ref labels on the commit's row.
- **Done when:** web screenshot of the sample repo with a visible merge; CI green.

### S15 — Commit details
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `commit.show` command (metadata and files changed with `git diff-tree`) and details
  panel in the UI.
- **Done when:** command test on a temporary repo; the panel shows the data of the selected
  commit; CI green.

### S16 — Diff parser
- [x] **Agent:** `git-domain`
- **Goal:** `Diff`, `FileDiff`, `Hunk`, `Line` and `parse_diff(&[u8])` for unified diff,
  with renames, new and deleted files, binaries, "no newline at end of file".
- **Done when:** tests with captured output; CI green.

### S17 — Diff view
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `diff.worktree`, `diff.index`, `diff.commit` commands; view with line numbers,
  colors for additions and removals, hunk headers.
- **Done when:** command tests; the diff opens from the details panel; CI green.

## Phase 3 — Changing locally

### S18 — Stage and unstage of files
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `index.stage`, `index.unstage` and stage area in the UI ("uncommitted changes" row
  at the top of the list).
- **Done when:** integration tests; `safety-reviewer` review; CI green.

### S19 — Patch builder
- [x] **Agent:** `git-domain`
- **Goal:** patch builder for selected lines (§3), in both directions
  (stage and unstage).
- **Done when:** `insta` snapshots and tests that apply the patch with `git apply --check` on a
  temporary repo; CI green.

### S20 — Stage by hunk and by line
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `index.stage_lines`, `index.unstage_lines`: builder patch applied
  by a strict applier in the engine (each hunk only at its position) and written with
  `hash-object --no-filters` / `update-index --index-info`; hunk and line selection in the
  diff view.
- **Done when:** integration tests on files with several hunks; `safety-reviewer` review;
  CI green.

### S21 — Commit
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `commit.create` (message via stdin, `amend` option), with hooks and signing
  according to the user's configuration; message box in the stage area.
- **Done when:** integration tests, also with a failing `pre-commit` hook; CI green.

### S22 — Operation journal and undo
- [x] **Agent:** `git-engine`
- **Goal:** journal (§7) for the commands that move refs; `edit.undo` and `edit.redo` with
  a check that the refs have not changed in the meantime.
- **Done when:** tests: commit then undo brings the branch back to the previous commit; undo refused
  if the ref was moved from outside; `safety-reviewer` review; CI green.

### S23 — Discarding changes with backup
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `worktree.discard` with `confirm`, `git stash create` backup and backup ref
  (§7), undoable with `edit.undo`; confirmation in the UI.
- **Done when:** tests: discard, then undo restores the file identical; without `confirm` nothing
  happens; `safety-reviewer` review; CI green.

### S24 — Branches
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `branch.create`, `branch.checkout` (clear error with conflicting changes),
  `branch.delete` (`confirm` if not merged), `branch.rename`; context menu in the refs
  column.
- **Done when:** integration tests, also with names starting with `-`; `safety-reviewer` review;
  CI green.

## Phase 4 — Remotes

### S25 — Fetch
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `remote.fetch` in the background with progress from stderr (`--progress`) and recognized
  authentication errors; button in the bar.
- **Done when:** tests with a local remote (`git init --bare` in a temporary folder); CI green.

### S25b — Graph of all refs
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** the graph also shows the commits of unmerged branches and those just downloaded
  on `origin/*`: `repo.log {"all": true}` starts from local and remote branches, tags and HEAD (also
  detached), without stashes or backups; the UI uses it for the graph.
- **Done when:** integration tests (unmerged branch, remote branch after a fetch, stash and
  backups excluded, detached HEAD, contiguous pages) and on the `MemoryBackend`; CI green.

### S26 — Pull and push
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `remote.pull` (strategy according to the configuration: merge or rebase) and
  `remote.push` (setting the upstream on the first push; `--force-with-lease` only with
  `confirm`).
- **Done when:** tests with a local remote, also a push rejected because it is not fast-forward;
  `safety-reviewer` review; CI green.

### S27 — Remote management
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `remote.list`, `remote.add`, `remote.remove`; ahead/behind visible next to the
  branches.
- **Done when:** integration tests; CI green.

### S27b — Deleting branches on the remote
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `remote.delete_branch` (always `confirm` with `expected`, the commit of the local
  remote-tracking branch; backup `refs/project/backup/push-delete-...`; `--force-with-lease`, never
  `--force`); "Delete from the remote…" in the menu of the remote branches
  ([git/sync.md](git/sync.md)).
- **Done when:** integration tests (confirmation, lease that fails because the branch moved or is
  gone, names with `-`, `pre-push` hook) and on the `MemoryBackend`; `safety-reviewer` review; CI
  green.

## Phase 5 — Advanced features

### S28 — Stash
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `stash.push`, `stash.apply`, `stash.pop`, `stash.drop` (`confirm`); stashes in the
  left column and in the graph.
- **Done when:** integration tests; `safety-reviewer` review; CI green.

### S29 — Merge and the "in progress" state
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `merge.start`, `merge.abort`, `merge.continue`; banner in the UI when the repo is
  in merge, rebase, cherry-pick or revert, with the conflicted files.
- **Done when:** tests with the S07 conflict scenario; CI green.
- [x] `git-engine` part: commands `merge.start`, `merge.continue`, `merge.abort` and the
  `repo.operation` read for the banner ([git/merge.md](git/merge.md)).
- [x] `egui-ui` part: in-progress operation panel with the conflicted files, "Continue the
  merge…" and "Abort the merge…" (with confirmation), "Merge into «branch»" from the branch, tag and
  commit menus; web demo with a conflicting branch (§8 of the architecture).
- [x] Follow-up (`git-engine`): `remote.pull` in a merge that stops on conflict leaves the merge in
  progress like `merge.start` (`in_progress`, `conflicts`; you leave with `merge.continue` or
  `merge.abort`) instead of aborting it; in a rebase it stays aborted until S32
  ([git/sync.md](git/sync.md)).

### S30 — Conflict editor
- [x] **Agent:** `egui-ui`, with `git-domain` for the marker parser
- **Goal:** three-part view (base, ours, theirs) and editable result; choice per
  block; marks as resolved with `index.stage`.
- **Done when:** conflict marker parser tests; complete resolution of a
  conflict from the UI; CI green.

### S30b — Name and visual identity
- [x] **Agent:** none (small, done in session)
- **Goal:** the app is called **BinariGit**: name visible in the desktop window, in the web
  `<title>`, in the CLI and in the README; icon, logo and banner in `assets/` (source SVGs, PNGs
  generated with `assets/render.sh`); window icon (`viewport.icon`) and web favicon.
  The technical names stay: crates and binaries `project-*`, refs `refs/project/backup/...`, backup
  identity, command ids.
- **Done when:** the desktop and web apps show name and icon; CI green.

### S31 — Cherry-pick and revert
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `commit.cherry_pick`, `commit.revert` from the commit's context menu, with
  the conflict handling of S29.
- **Done when:** integration tests; CI green.
- [x] `git-engine` part: commands `commit.cherry_pick`, `commit.revert`, `cherry_pick.continue`,
  `cherry_pick.abort`, `revert.continue`, `revert.abort` and `continue`/`abort` of
  `repo.operation` for cherry-pick and revert ([git/cherry-pick.md](git/cherry-pick.md)).
- [x] `egui-ui` part: "Cherry-pick onto «branch»" and "Revert" in the commit menu (parent
  dialog for a merge commit); operation panel with the `continue`/`abort` commands of
  `repo.operation` for merge, cherry-pick and revert (`crates/ui/src/pick.rs`).

### S31b — Languages (i18n): infrastructure and UI
- [x] **Agent:** `egui-ui` (infrastructure and first modules), then several `egui-ui` in parallel on the
  remaining modules
- **Goal:** the app in **Italian and English** with [Fluent](https://projectfluent.org/).
  New crate `project-i18n` (L0, no dependency on project crates): `.ftl` files per
  language and per area (`crates/i18n/locales/{it,en}/<area>.ftl`, included with `include_str!`, so
  it also works in wasm), `Lang` (`It`, `En`), translation with key and parameters (Fluent
  plurals: "1 file" / "3 files"). App language: **English**, not selectable; Italian stays
  as a second Fluent language. All the egui UI texts go through keys.
  These stay as they are: CLI, MCP, descriptions of the catalog commands, documents, git text.
- **Done when:** tests that the two languages have the same keys and that every key used in
  code exists; no visible text written in the UI code; screenshot in English; CI
  green.
- [x] UI migrated: crate `project-i18n` (Fluent, `tr!`), one `.ftl` area per function in
  `crates/i18n/locales/{it,en}/` (including `app` and `common`), app always in English, Italian
  only as a second Fluent language ([i18n.md](i18n.md)). The engine errors remained to do (S31c).

### S31c — Languages (i18n): engine error messages
- [x] **Agent:** `git-engine` — `Message` (key + parameters, `msg!` macro) in `EngineError`,
  `engine*.ftl` areas in it/en, `GitWithReason`, key and parameter tests; the UI uses
  `EngineError::text()`. `warnings` and journal descriptions are also `Message`s (in JSON
  `{"text", "key", "args"}`). All the program's text (UI, CLI, MCP, catalog, core,
  domain, `MemoryBackend`) is in English; Italian exists only as a second Fluent language
  (`crates/i18n/locales/it`). The whole repository (program text, comments, tests, docs) is now
  in English; the `test-italiano` feature is gone and the UI tests run in English.
- **Goal:** the `EngineError` errors shown to the user (`NotAllowed`,
  `ConfirmRequired`, `InvalidParams`... ) carry a key and parameters instead of the already
  composed text; `Display` is the English text (CLI, MCP, tests), the UI shows them in its
  language. Git's text (`stderr`) stays as it is.
- **Done when:** no error message composed with `format!` in the engine and backends;
  tests that every key exists in the two languages; CI green.

### S31d — Desktop only: wasm removed
- [x] **Agent:** none (small, done in session)
- **Goal:** remove `apps/project-web`, the wasm clippy in `cargo xtask ci`, trunk and the web
  targets of the `Makefile`; explore the UI on the desktop app instead: `scripts/demo-repo.sh`
  (`make demo-repo`: real repo with merge, tag, remote ahead, stash, the branch `experiment`
  in conflict and local changes), `make desktop-start`/`desktop-stop` (app on Xvfb `:99`
  with focus, driven with `xdotool` and photographed with `import`).
- **Done when:** CI green; the app explored with clicks and typing on the demo repo.

### S32 — Interactive rebase
- [x] **Agent:** `git-domain` (plan), `git-engine` (execution)
- **Goal:** rebase plan (pick, reword, squash, fixup, drop, reordering) as pure data;
  execution with `GIT_SEQUENCE_EDITOR` writing the plan; `rebase.abort` and `rebase.continue`.
  With these, `remote.pull` in a rebase stopped on conflict will also stay in progress instead of
  aborting (like the merge already does, [git/sync.md](git/sync.md)).
- **Done when:** integration tests for every plan action; `safety-reviewer` review;
  CI green.
- [x] `egui-ui` addition: "Continue rebase…"/"Abort rebase…" in the operation panel (`Kind::Rebase`
  in `crates/ui/src/merge.rs`) and the pull notices for a stopped rebase, so a pull rebase left in
  progress can be concluded from the app.

### S33 — Rebase by dragging
- [x] **Agent:** `egui-ui`
- **Goal:** reorder, combine and delete commits by dragging them in the list, with a plan
  preview before running.
- **Done when:** web screenshot with the plan in preview; the rebase run from the UI gives the
  same result as the S32 test; CI green.

### S34 — Blame and file history
- [x] **Agent:** `git-domain` (`--porcelain` parser), then `git-engine` and `egui-ui`
- **Goal:** `file.blame`, `file.log` (with `--follow`) and their views.
- **Done when:** parser and command tests; CI green.
- Done: parsers, commands and `CliBackend`; UI with "Blame"/"File history" in the file menus of
  the commit details and the stage area, a view in place of the graph (`crates/ui/src/file.rs`,
  `view/file_view.rs`), requests in the background cancelled when replaced.

### S35 — Multiple repos and recent repos
- [x] **Agent:** `egui-ui`
- **Goal:** tabs with several open repos; list of recent repos saved between one launch and
  the next.
- **Done when:** reopening the app with the previous tabs; CI green.
- Done: one `Tab` per repo with its own executor and `Session` (per-repo undo journal, results
  land in their tab even when hidden), tab strip above the top bar, "Recent" menu and list on
  the empty screen (`crates/ui/src/tabs.rs`); open tabs, the one shown and the recent repos saved
  in the eframe storage as soon as they change, reopened at startup.

### S36 — Huge repos: commit-graph (no `gix`)
- [x] **Agent:** `git-engine` (done), then `egui-ui` (offer in the UI)
- **Goal:** measured `repo.log` on the Linux kernel (1.5M commits): the slowness is all `git log
  --date-order` without a commit-graph (plain `git log` 22 ms), so `gix` is dropped (the order needs
  the whole walk anyway, whoever reads it). Instead `repo.optimize` writes the commit-graph (`git
  commit-graph write --reachable`) and `repo.open` reports `commit_graph`; the UI offers the command
  when the graph is missing and the first log page is slow. Contract and details in
  [git/reading.md](git/reading.md).

  | `repo.log` on the kernel | without commit-graph | with commit-graph |
  | --- | --- | --- |
  | `{"limit":500}` | ≈ 15.8 s (14.3 s) | 42 ms (43-46 ms) |
  | `{"all":true,"stashes":true,"limit":500}` | ≈ 15.8 s (14.2 s) | 1.36 s (1.33-1.38 s) |
  | `{"skip":1000000,"limit":500}` | ≈ 15.8 s (14.7 s) | 0.96 s (0.86-0.91 s) |
  | writing the graph, once | | ≈ 18.8 s (`repo.optimize`: 19.5 s) |

  In brackets: re-measured with the release `project-cli` and `repo.optimize`.
- **Done when:** `repo.optimize` and `commit_graph` with tests on the `MemoryBackend` and on temp
  repos (same `repo.log` before and after); the UI offers `repo.optimize` (in the background,
  cancellable, with progress) when `commit_graph` is `false` and the first page took long; CI green.
- Done (engine): `repo.optimize`, `commit_graph` in `repo.open`, `CliBackend` in
  `crates/git/src/backend/maintenance.rs`, tests in `crates/git/tests/optimize.rs`.
- Done (UI): commit-graph notice under the bar (`crates/ui/src/optimize.rs`,
  `view/optimize_view.rs`, keys in `optimize.ftl`): shown when `commit_graph` is `false` and the first
  log page took > 1 s (`SLOW_FIRST_PAGE`); "Optimize" runs `repo.optimize` with progress and "Stop" in
  the bar, then reloads; "Not now" hides it for the tab. Tests in `crates/ui/src/optimize_tests.rs`;
  checked on the kernel (first page 21 s in the debug app, notice, ~25 s optimize, reload).

### S37 — Packaging: Linux AppImage and Windows zip
- [x] **Agent:** `git-engine`
- **Goal:** `make appimage` builds `target/appimage/BinariGit-<version>-x86_64.AppImage` with a
  pinned, checksum-verified appimagetool; `make windows` cross-compiles (`x86_64-pc-windows-gnu`,
  mingw-w64) `target/windows/BinariGit-<version>-x86_64-windows.zip` (`BinariGit.exe` with the
  icon, `README.txt`). Each with `SHA256SUMS.txt`; git is not bundled. No deb; MSI and signing
  later (see also [ROADMAP.md](../ROADMAP.md)). Details in `packaging/README.md`. GitHub Actions
  (`.github/workflows/package.yml`, both on Ubuntu) uploads them as artifacts and attaches them to
  a Release on `v*` tags.
- **Done when:** the AppImage starts on a clean Ubuntu 22.04 (and 24.04) container; the Windows
  zip builds (tested by hand on a Windows PC); CI green.

## Phase 6 — Polish and distribution

Order decided on 2026-10-24 after analysing the open items of [ROADMAP.md](../ROADMAP.md) (deb left
out on purpose).

### S38 — `cargo deny` in CI
- [x] **Agent:** `git-engine`
- **Goal:** licenses, bans and sources (deterministic, no network) in `cargo xtask ci`;
  advisories (a database that changes every day) in a weekly GitHub job and on pull requests to
  `master`, so a new advisory never blocks a step at random. `deny.toml` comments in English.
- **Done when:** `cargo xtask ci` runs `cargo deny check licenses bans sources`; the advisories
  workflow exists; CI green.
- Done: `deny()` in `xtask/src/main.rs` (skipped with a warning if `cargo-deny` is missing locally,
  error with `CI` set); `make setup` installs it; `ci.yml` installs it with
  `taiki-e/install-action`; `.github/workflows/audit.yml` (Mondays, PRs to master, by hand).

### S39 — Non-blocking file dialogs
- [x] **Agent:** `egui-ui`
- **Goal:** the folder dialog (`rfd::AsyncFileDialog`) no longer blocks the UI thread: the window
  keeps repainting (progress of a fetch or `repo.optimize`) while it is open; parented to the main
  window. Remove `pick_file`/`save_file` from `Platform` (template leftovers, unused).
- **Done when:** on Xvfb the window repaints with the dialog open; CI green.
- **Done:** `NativePlatform` keeps an `AsyncFileDialog` parented to the window (built in the
  eframe creator) and waits for it with `pollster` on a job thread; one dialog at a time
  (`App::picking`); `Platform` lost `pick_file`/`save_file`/`Picked` and the unused
  `Capabilities` fields (only `open_folder` is left).

### S40 — Refresh when the repo changes
- [x] **Agent:** `egui-ui` (watcher in the desktop app), `git-engine` if the engine needs a hook
- **Goal:** the open tabs reload refs, status and log when `.git/` or the worktree change outside
  the app (terminal, an agent through MCP), debounced, ignoring the app's own writes and
  `target/`-like ignored folders. Through `Platform`, implemented in `apps/project` (crate `notify`).
- **Done when:** a `git commit` in a terminal shows up in the app without Refresh; CI green.
- **Done:** `Platform::watch(repo, on_change) -> Option<Watch>` (default `None`); desktop
  (`apps/project/src/watch.rs`): `notify` on the git directory (and `refs/` recursive; for a
  linked worktree also the common directory from `commondir`), no worktree watch; reads, `*.lock`,
  `objects/`, `logs/` ignored; 300 ms debounce (at most 2 s). UI (`crates/ui/src/refresh.rs`):
  per-tab flag, dropped during the tab's write and for 600 ms after it; re-read only for the tab
  shown, not with a dialog open or a command running (stays dirty); focus gained re-reads the tab
  shown (worktree edits). The light refresh re-reads status, history, remotes, stashes, then refs;
  the log only if refs or HEAD changed, as many commits as loaded (`CommitList::reload`), so
  selection and scroll stay. Manual Refresh unchanged.

### S41 — Windows MSI
- [ ] **Agent:** `git-engine`
- **Goal:** after the hand test of the S37 zip on Windows, an unsigned MSI built on Linux with
  `wixl` (`msitools`): per-user install, Start menu shortcut, icon, uninstall; in `package.yml`.
- **Done when:** the MSI installs and uninstalls on a Windows PC (by hand); CI green.
- **Status:** built, waiting for the hand test on Windows (install, Start menu, upgrade over an
  older MSI, uninstall). `make windows` also builds `BinariGit-<version>-x86_64.msi` from
  `packaging/binarigit.wxs` (per-user in `%LOCALAPPDATA%\Programs\BinariGit`, no dialogs,
  `MajorUpgrade`); `package.yml` uploads it and attaches it to the Release. Details in
  `packaging/README.md`.

### S42 — macOS build (unsigned DMG)
- [ ] **Agent:** `git-engine`
- **Goal:** only if a Mac is available for testing: `.app` bundle and DMG built on a
  `macos-latest` runner (free for the public repo), universal or aarch64.
- **Done when:** the DMG opens and the app starts on a Mac (by hand); CI green.

### S43 — Code signing (Windows and macOS)
- [ ] **Agent:** `git-engine`
- **Goal:** when the costs are decided: Windows signing from Linux (`jsign`/`osslsigncode` with a
  cloud certificate, e.g. Certum Open Source or Azure Trusted Signing); macOS signing and
  notarization (`rcodesign`, Apple Developer Program). Secrets only in GitHub, never in the repo.
- **Done when:** signed packages from `package.yml`; SmartScreen/Gatekeeper checked by hand.

### S44 — UI control for agents (only if still needed after S40)
- [ ] **Agent:** to be decided
- **Goal:** as in `ARCHITECTURE-rust.md` §6: off by default, loopback only, token in a file
  readable only by the user; drive the open app (tabs, selection, screenshots). Writes keep the
  same confirmations as the UI.
- **Done when:** to be defined with the design.

## Phase 7 — Repository management

Gaps compared with the big clients (GitKraken & co.), in order of daily use. Each command goes in
the file of its function in [git/](git/) before the code (contract, `CliBackend`, undo and backup).

### S45 — Reset of the current branch
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer`
- **Goal:** `branch.reset {"target", "mode": "soft"|"mixed"|"hard", "confirm"?}` moves the current
  branch (or a detached HEAD) to `target` (a rev) in the [git/rules.md](git/rules.md) style; new file
  `git/reset.md`. `soft` touches only the ref; `mixed` also the index, with the index backup of
  stage/unstage saved on its own; `hard` with changes in the worktree or index asks for `confirm`
  and first saves them as in `worktree.discard` (`stash create` + byte-for-byte backup,
  `refs/project/backup/reset-...`; no backup → nothing is written; untracked files are not
  touched). Refused during an operation in progress (merge, rebase, cherry-pick, revert, bisect),
  on a branch without commits and on a `target` that is not a commit. A `JournalEntry` with HEAD
  and the branch before and after, so `edit.undo` puts the ref back (the worktree of a `hard`
  stays in the backup, and the undo says so). Result with `warnings` if the commits that leave
  the branch are already on its upstream (the next push will need `--force-with-lease`).
  UI: "Reset <branch> to here" in the commit menu with the three modes and the confirmation
  dialog listing the files that a `hard` overwrites.
- **Status:** engine and backend done (`branch.reset`, `branch.reset_preview`, [git/reset.md](git/reset.md));
  UI done ("Reset … to here…" in the commit menu, dialog with the three modes and the plan of
  `branch.reset_preview`: `crates/ui/src/reset.rs`, `view/reset_view.rs`); `safety-reviewer` review done (hidden files and
  replaced tracked folders checked before the ref moves).
- **Done when:** integration tests (three modes, `hard` with changed, staged, CRLF and conflicted
  files, detached HEAD, `target` that is not an ancestor, undo/redo, refs changed from outside
  between confirmation and write) and on the `MemoryBackend`; `safety-reviewer` review; CI green.

### S46 — Clone and new repository
- [x] **Agent:** `git-engine`, then `egui-ui`; `git-scenarios` for the edge cases
- **Goal:** `repo.clone {"url", "path", "branch"?, "depth"?}` and `repo.init {"path",
  "branch"?}`, commands without an open repo (as `repo.open`) that open the new repo at the end;
  new file `git/clone.md`. Destination absent or an empty directory, never over existing files
  (`NotAllowed`). Clone in the background with progress from stderr (`--progress`), cancellable,
  the same recognized authentication errors as `remote.fetch` (`GIT_TERMINAL_PROMPT=0`: the
  credentials come from the user's git configuration); `--end-of-options` before the URL; with a
  cancel or an error the folder is removed only if the command created it. `repo.init` with
  `git init` (initial branch from `branch` or from `init.defaultBranch`). UI: "Clone…" and
  "New repository…" in the File menu and on the empty screen (URL, folder with the non-blocking
  dialog of S39, optional branch), the repo opens in a new tab and goes in the recent ones.
- **Status:** engine and backend done (`repo.clone`, `repo.init`, [git/clone.md](git/clone.md):
  `RepoOpener::clone_repo`/`init_repo`, `Session::clone_repo`/`init_repo`, refused over MCP); UI
  done (`crates/ui/src/clone.rs`, `view/clone_view.rs`: File menu and empty screen, dialog with
  "Browse…", progress and "Cancel" in the dialog, the clone runs in a tab's session that joins the
  tabs and the recent list when the repo is open).
- **Done when:** tests with a local remote (`file://` and a path), a URL starting with `-`, a
  non-empty destination, a cancel midway (no folder left), `depth`, an empty remote; init with
  and without `branch`; CI green.

### S47 — Tags: delete and push
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer`
- **Goal:** next to `tag.create` ([git/branch.md](git/branch.md)): `tag.delete {"name",
  "confirm"}` (always `confirm`; the tag object of an annotated tag saved in
  `refs/project/backup/tag-delete-...` before deleting, `JournalEntry` so undo recreates it on the
  same value). In [git/sync.md](git/sync.md): `remote.push_tag {"remote", "name"}` (only
  `refs/tags/<name>`, never `--force`: a tag already on the remote with another value is a clear
  error) and `remote.delete_tag {"remote", "name", "expected", "confirm"}` as
  `remote.delete_branch` (`--force-with-lease` with the expected value, backup
  `refs/project/backup/push-delete-...`). UI: tag menu in the refs column ("Push to <remote>",
  "Delete…", "Delete from the remote…").
- **Done when:** integration tests with a local remote (lightweight and annotated tag, tag already
  on the remote with the same or another value, lease that fails, names with `-`, undo/redo of the
  local deletion) and on the `MemoryBackend`; `safety-reviewer` review; CI green.

### S48 — Search in the history
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `repo.search {"query", "in"?: ["message", "author", "id"], "path"?, "all"?, "skip"?,
  "limit"?}` (read-only, in [git/reading.md](git/reading.md)) returns the ids of the matching
  commits in the same `--date-order` as `repo.log`, so the graph stays whole: the search
  highlights, it does not filter. Literal text (`--fixed-strings`, `-i`), never a regex from the
  user; `id` = prefix of the hash; `path` with `--literal-pathspecs`. UI: search field (Ctrl+F)
  above the list, matches highlighted, "next"/"previous" with `CommitList::seek` (also on pages
  not loaded yet), number of matches; Escape closes.
- **Done when:** tests (regex characters taken literally, non-UTF-8 message, author by name and
  by email, short hash, `path` with a rename, `all` with an unmerged branch, contiguous pages) and
  on the `MemoryBackend`; desktop screenshot on Xvfb with highlighted matches; CI green.

### S49 — Settings window
- [x] **Agent:** `egui-ui`
- **Goal:** today the preferences are scattered (theme in a title bar menu, unified/side by side
  in the diff view) and the language cannot be chosen (`project_i18n::set_lang` exists, the app
  always starts in English). A "Settings…" window (File menu in the title bar, Ctrl+,) with the
  sections **General** (theme: as the system / light / dark; language: as the system / Italiano /
  English, applied at once) and room for the next ones. One `Settings` struct in `crates/ui`, saved in
  the eframe storage under its own key as the tabs (`crates/ui/src/tabs.rs`), written only when it
  changes, unknown or missing fields → defaults (`#[serde(default)]`, so older saves keep working).
  The theme menu stays as a shortcut to the same setting; the system language comes through
  `Platform` (implemented in `apps/project`), `None` → English. Settings never go through the
  `Registry`: they do not touch the repo. Texts in `settings.ftl`.
- **Done when:** UI tests (round trip of the storage, an old save without the new fields, language
  applied without restarting); desktop screenshot on Xvfb of the window in Italian; CI green.

### S50 — Auto fetch
- [x] **Agent:** `egui-ui` (`git-engine` only if `remote.fetch` needs a change)
- **Goal:** each open tab runs `remote.fetch` on a timer, interval in the S49 settings
  (**Remotes** section: off / 1 / 5 / 15 minutes, default 5). Only fetch, never pull: local
  branches and files are not touched. Skipped (and retried at the next tick) with a dialog open, a
  command running or an operation in progress (merge, rebase, cherry-pick, revert); hidden tabs
  fetch when shown again if their interval has passed; never two fetches of the same tab at once.
  Authentication error (`GIT_TERMINAL_PROMPT=0`, the credentials come from the git
  configuration): auto fetch suspended for that tab, one notice under the bar with "Retry",
  no dialog at every tick. Network error: doubled wait up to 30 minutes, then back to the
  interval; only an icon in the bar. After a fetch the S40 light refresh (selection and scroll
  stay) and, if remote branches moved, a discreet notice ("3 new commits on origin/main"). A
  manual Fetch restarts the timer.
- **Done when:** UI tests with a fake clock (interval, skips, backoff, suspension on an
  authentication error and Retry, hidden tab); by hand on Xvfb: a commit pushed to a local
  remote from a terminal shows up in the graph without pressing Fetch; CI green.

### S51 — Tracking branches and upstream
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer`
- **Goal:** today a remote branch (`origin/feature`) cannot become a local branch that pulls from
  it: `branch.checkout` uses `--no-guess`, `branch.create` never sets an upstream, and
  `remote.pull` then refuses ("set the upstream"). Add:
  - `branch.create` gains `"track"?: bool`: allowed only when `start` resolves to a
    remote-tracking branch `refs/remotes/<remote>/<branch>` of a configured remote (otherwise
    `InvalidParams`); after creating the ref it writes `branch.<name>.remote` and
    `branch.<name>.merge = refs/heads/<branch>` (like `git branch --track`). If the config write
    fails the ref is removed again (nothing half-done). The journal entry also carries the config
    so `edit.undo` removes branch AND config, redo recreates both (reuse the `branch_config`
    mechanism of `branch.delete` in [git/branch.md](git/branch.md)).
  - `branch.set_upstream {"name", "upstream": "<remote>/<branch>" | null}` (`Access::Write`):
    sets or removes the upstream of a local branch; upstream must be an existing remote-tracking
    branch of a configured remote (a remote whose name contains `/` must resolve unambiguously).
    Only `--local` config. Journal entry with the upstream before/after; undo/redo only if the
    config is still the value left by the command (`UndoConflict` otherwise). Result:
    `{"branch", "upstream", "previous", "refs", ...journal}`.
  - Docs in [git/branch.md](git/branch.md), CLI examples in [git/cli.md](git/cli.md), README
    command list.
  - UI (later, `egui-ui`): "Check out" on a remote branch row → local branch with the same name
    tracking it (or the existing local branch that already tracks it), name prompted if taken;
    "Set upstream…"/"Unset upstream" in the local branch menu.
- **Done when:** integration tests (track from `origin/x`, remote name with `/`, `track` with a
  local start refused, name starting with `-`, set/unset upstream, undo/redo of both, config
  changed from outside before undo) and on the `MemoryBackend`; `safety-reviewer` review; CI
  green.
- **Status:** done. Engine: `branch.create` `track`, `branch.set_upstream`, journal field
  `upstream`, `GitRead::local_upstream`, `GitRefs::write_upstream`. UI (`crates/ui/src/tracking.rs`):
  "Checkout" (menu and double click) on a remote branch reuses the local branch that tracks it or
  creates `<branch>` with `track` and checks it out, name taken → new-branch dialog prefilled;
  "Track `<remote>/<branch>`" checkbox in the new-branch dialog from a remote branch; "Set
  upstream…" window (filter, virtualized list, `<remote>/<same name>` preselected) and "Unset
  upstream" in the local branch menu.

### S52 — Credential prompts
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer`
- **Goal:** network commands (fetch, pull, push, push_tag, delete_branch, delete_tag, clone) run
  with stdin closed, `GIT_TERMINAL_PROMPT=0` and `setsid`: without a configured credential helper
  or ssh-agent they only fail with `Auth`. The app asks the user instead
  ([git/sync.md](git/sync.md), "Credential prompts"). L5: trait `CredentialPrompter` (`ask` gets a
  `CredentialRequest {kind: Username | Password | Passphrase | HostKey | Other, prompt, remote,
  url}`, returns the answer or `None` = cancelled), optional on `CliOpener` (set by the L7 app;
  absent in MCP and tests → today's behaviour). L6: askpass bridge for the network calls (listener
  on `127.0.0.1:0` per command, 32-byte random token, `GIT_ASKPASS`/`SSH_ASKPASS` = the app's own
  executable, `SSH_ASKPASS_REQUIRE=force`, `PROJECT_ASKPASS=<port>:<token>`); cancel →
  `EngineError::AuthCancelled`, never retried. L7: both apps run as askpass client first thing in
  `main` when `PROJECT_ASKPASS` is set. Secrets never logged, in errors, journal, progress or
  `Debug`; not stored by the app (git's credential helper stores them after success).
- **Done when:** integration tests against a dummy HTTP server that asks for Basic auth (prompter
  gets Username and Password, git sends the answers; cancel → error; no prompter → unchanged),
  wrong token rejected; desktop dialog (egui-ui) fills the stub prompter; `safety-reviewer`
  review; CI green.
- **Status:** done. Desktop dialog (`crates/ui/src/credentials.rs`, `view/credentials_view.rs`):
  `ask` queues the question to the App (one modal at a time, above every dialog), masked field
  with Show/Hide for secrets, "Trust and continue" for host keys (no default), Enter/Escape;
  the typed text is wiped on close, the field's egui state dropped; a question left open after
  its command ended closes with no answer. `AuthCancelled` is a notice (auto fetch suspends).
  The CLI has no prompter yet (no echo-off crate in the workspace).

### S53 — Compare two revisions
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `diff.commit` only compares a commit with its parent. Add the read-only `diff.range
  {"from", "to", "merge_base"?: bool, "path"?}`: the diff of `to` against `from` (`git diff from
  to`), or with `merge_base: true` what `to` brings since it diverged from `from` (`from...to`, i.e.
  against the merge base; no merge base → clear error). Same result shape, renames handling, size
  limits and binary handling as `diff.commit` (same parser and code path), plus `{"from", "to",
  "base"?}` as full oids. Without `path`: every changed file with its hunks, as `diff.commit`. Revs
  after `--end-of-options`, paths after `--` with `--literal-pathspecs`; a rev that is not a commit
  → `InvalidParams`. Docs in `impl-docs/git/reading.md`, examples in `impl-docs/git/cli.md`, README
  command list. UI: Ctrl+click a second commit in the list → details panel "Compare A ↔ B" with
  files and diff; "Compare with the current branch" in the branch menu (`merge_base: true`).
- **Done when:** integration tests (two unrelated commits, merge_base with diverged branches, no
  common base, rename, binary, path filter, rev starting with `-`, tag and branch names) and on the
  `MemoryBackend`; desktop screenshot; CI green.
- **Status:** done. Engine: `diff.range`, `GitRead::commit_id`/`common_base`, `DiffSpec::Range`;
  tests in `crates/git/tests/range.rs` and `crates/engine/src/builtin/range_tests.rs`. UI:
  `crates/ui/src/compare.rs` (`CompareBox`, ancestor order on the loaded rows), details panel in
  `view/compare_view.rs` (Swap, Back/Esc, files through `changed_files`, file diff as
  `DiffSource::Range`), Ctrl/Cmd+click and "Compare with the selected commit" in the commit
  menu, "Compare with `<current>` (what it brings)" in the branch menu; tests in
  `crates/ui/src/compare_tests.rs`.

### S54 — Delete untracked files
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer`
- **Goal:** `worktree.discard` never touches untracked files (by design, `impl-docs/git/discard.md`),
  so a new file the user wants gone can only be deleted outside the app. Add `worktree.clean
  {"paths": [path, ...], "confirm": true}` (`Access::Write`), the safe `git clean` for named files:
  - Only untracked, non-ignored paths as `repo.status` reports them (a directory path = the
    untracked files under it that status lists; with `status.showUntrackedFiles=normal` a whole
    untracked dir is one entry, expand it with `git ls-files --others --exclude-standard -z --
    <dir>`). A tracked, ignored, conflicted or nonexistent path → `InvalidParams`/`NotAllowed`
    listing them, nothing deleted. Nested git repos (a dir with `.git`) and submodules refused.
    Symlinks deleted as links, never followed.
  - Always `confirm` (without it: `ConfirmRequired` with the file list and total size).
  - Backup **before** deleting, and nothing deleted if the backup fails: the exact bytes and mode
    of every file go into a commit `refs/project/backup/clean-<timestamp>` built with a temporary
    index (`GIT_INDEX_FILE`, `git update-index --add` / `hash-object -w` with `--no-filters` so
    CRLF/filters don't alter bytes; check byte-for-byte as `worktree.discard` does). The user's
    index is never touched.
  - Delete files, then remove directories left empty by the deletion (only those, never
    pre-existing empty dirs outside the request).
  - `JournalEntry` so `edit.undo` restores the files from the backup, only where the path is absent
    again (a file recreated meanwhile → `UndoConflict`, nothing overwritten); redo deletes again
    only if the files still match the backup bytes.
  - Result: `{"deleted": [path], "backup", "bytes", "warnings", "status", ...journal}`.
  - Docs: new section in `impl-docs/git/discard.md`, CLI examples in `impl-docs/git/cli.md`, README.
  - UI (later): "Delete…" on untracked files in the stage area (and "Delete all untracked…"),
    confirmation dialog with the list.
- **Done when:** integration tests (file, untracked dir, nested dir, CRLF bytes with autocrlf,
  binary, executable bit, symlink, ignored refused, tracked refused, nested repo refused, name
  starting with `-`, non-UTF-8 name if the helper supports it, backup failure → nothing deleted,
  undo/redo, file recreated before undo) and on the `MemoryBackend`; `safety-reviewer` review; CI
  green.
- **Status:** done. `worktree.clean`, `GitIndex::clean_plan`/`clean`/
  `restore_cleaned`, `JournalEntry::clean`; plan in `crates/engine/src/git/clean.rs`, `CliBackend`
  in `crates/git/src/backend/clean.rs` (status is read with `--untracked-files=all`, so no
  `ls-files` expansion is needed; backup commit has no parent; undo/redo ignore HEAD); tests in
  `crates/git/tests/clean.rs`, `crates/engine/src/git/memory/clean.rs`,
  `crates/engine/src/builtin/clean.rs`. UI: `crates/ui/src/clean.rs` (`CleanBox`, tests in
  `clean_tests.rs`), "Delete…" in the context menu of untracked files and "Delete all untracked
  files…" in the "⋯" menu of the unstaged list (`view/stage_view.rs`; the stage area has no
  multi-selection), dialog `confirm_clean` in `view/confirm.rs` (scrollable list, count and total
  size from the `bytes` of the confirmation, `Done::confirm_bytes`; "Delete N files", Cancel
  focused, Enter never confirms); notice with the count and the `warnings`.

### S55 — Check out a commit (detached HEAD)
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer`
- **Goal:** going back to an old commit to try it is not possible today: `branch.checkout` takes
  only local branches and `--detach` is used only by its undo. Add `commit.checkout {"rev"}`
  (`Access::Write`): `git -c core.fsmonitor=false switch --detach --no-overwrite-ignore
  --end-of-options <full id>` with exactly the same checks, refusals and `CheckoutConflict`
  handling as `branch.checkout` ([branch.md](git/branch.md)): never forced, refused during an
  operation in progress or with conflicted files; a rev that is not a commit → `InvalidParams`;
  already there (detached at that commit) → `changed: false`, no journal. Journal entry HEAD
  before/after (same undo/redo as `branch.checkout`).
  - **Commits left behind**: when HEAD is detached and a checkout (this command *and*
    `branch.checkout`) moves away from a commit not reachable from any branch, tag or remote
    branch (`rev-list --count <HEAD> --not --branches --tags --remotes`, no replace objects), save
    `refs/project/backup/detached-<timestamp>` at that commit **before** switching (switch not run
    if the backup fails) and add a warning with the count and the backup name. No `confirm`
    needed: nothing is lost.
  - `repo.status`/`repo.refs` already expose a detached HEAD; check that `branch.create` with no
    `start` from a detached HEAD works (it is the "create a branch here" action) and document it.
  - Result: `{"head": HeadState, "previous", "changed", "warnings", "backup"?, "status",
    ...journal}`.
  - Docs in `impl-docs/git/branch.md`, examples in `impl-docs/git/cli.md`, README.
  - UI (later): "Check out this commit" in the commit menu (one-line explanation of detached
    HEAD), a top-bar indicator "Detached at <short id>" with "Create branch here…".
- **Done when:** integration tests (checkout of an old commit, tag and short id revs, rev starting
  with `-`, conflicting local changes, already detached there, leaving a detached commit not on any
  ref → backup ref + warning, leaving one that is on a branch → no backup, branch.checkout from a
  detached unreachable commit → backup, undo/redo, operation in progress refused) and on the
  `MemoryBackend`; `safety-reviewer` review; CI green.
- **Status:** done. `commit.checkout` in `crates/engine/src/builtin/branch.rs`;
  backup of a detached HEAD left behind inside `GitRefs::checkout` (both backends), so it also
  covers `branch.checkout` and undo/redo; tests in `crates/git/tests/detached.rs` and
  `crates/engine/src/builtin/checkout_tests.rs`. UI in `crates/ui/src/detach.rs` (tests in
  `detach_tests.rs`): "Check out this commit…" in the commit menu with a detached HEAD confirmation
  ("Don't ask again" = setting `skip_detach_confirm`, also in Settings → General), the
  `CheckoutConflict` dialog of `branch.checkout`, "Detached at <id>" in the top bar with "Create
  branch here…" (`branch.create` without `start`, then `branch.checkout`), commits saved when
  leaving a detached HEAD named in the notice of both checkouts.

### S56 — Discard by hunk and by line
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer`
- **Goal:** stage and unstage work by line, but `worktree.discard` only takes whole files. Add
  `worktree.discard_lines {"path", "lines", "digest", "confirm"}` (`Access::Write`): the selected
  changed lines of the `diff.worktree` diff of `path` go back to the index version, the others stay
  in the worktree. Same selection and digest as `index.stage_lines` (`StaleDiff` if the diff
  changed); the reverse patch is the `build_patch` "unstage" rule applied to the worktree diff (the
  worktree is its new side), computed with the strict `apply_patch` on the worktree content.
  - Only a tracked file with unstaged changes; the same refusals as `index.stage_lines`
    (binaries, links, submodules, conflicts, intent-to-add/new files, renames) and as
    `worktree.discard` (no initial commit, conflicts in the repo, a non-directory in the path).
  - **Filters and line endings:** the diff is of the clean content; the new worktree bytes are the
    smudged form of the new content (`hash-object -w` of it, then `cat-file --filters
    --path=<path>`), and only if the current worktree bytes clean to the diff's new side;
    otherwise `NotAllowed` (discard the whole file instead).
  - Always `confirm` (without it: `ConfirmRequired` with the lines that would be lost). Backup
    before writing, as `worktree.discard` (the exact current bytes and mode in
    `refs/project/backup/discard-...`); no backup → nothing written; re-check the bytes right
    before writing (a file changed since the read → `StaleDiff`, nothing written); the mode is kept.
  - `JournalEntry` so `edit.undo` puts the old bytes back only if the file still has the bytes
    written (otherwise `UndoConflict`), and redo writes them again only if it still has the old ones.
  - Result: `{"status", "backup", ...journal}`. Docs: section in `impl-docs/git/discard.md`, CLI
    example in `impl-docs/git/cli.md`, README.
  - UI: in the unstaged diff, "Discard lines…"/"Discard hunk…" next to "Stage lines"/"Stage hunk",
    with the confirmation dialog (Cancel focused, Enter never confirms).
- **Done when:** integration tests (one line of a hunk, a whole hunk, added/removed/modified lines,
  end of file without newline, CRLF with `core.autocrlf`, a clean/smudge filter, executable bit
  kept, file changed after the read, stale digest, backup failure → nothing written, undo/redo,
  file changed before undo) and on the `MemoryBackend`; `safety-reviewer` review; CI green.
- **Status:** done. `worktree.discard_lines` in `crates/engine/src/builtin/discard.rs`;
  `discard_line_patch` (in `git/lines.rs`), `discard_lines_target`, `LinesBackup`/`LinesRestore` in
  `git/discard_lines.rs`; `GitIndex::discard_lines`/`restore_lines` on both backends
  (`crates/git/src/backend/discard_lines.rs`, `git/memory/discard_lines.rs`); journal field
  `lines`; tests in `crates/git/tests/discard_lines.rs` and on the `MemoryBackend`. UI: "Discard
  lines… (N)" in the selection bar and "Discard hunk…" on each hunk header of the unstaged diff
  only (disabled with the reason for a file that is not plainly modified), `lines::discard_plan`,
  `DiscardBox::start_lines` and the `confirm_discard_lines` dialog (Cancel focused, Enter never
  confirms; notice with the backup, status and diff reread, `StaleDiff` rereads them). `safety-reviewer`
  review done (the recorded mode is git's, so `core.fileMode=false` works; short temporary name).
  The backup records git's mode: with `core.fileMode=false` an executable file is `100644` there.
### S57 — Ignore files (`.gitignore`)
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer`
- **Goal:** an untracked file that should never be committed (build output, logs, editor files) can
  only be ignored by editing `.gitignore` outside the app. Add `worktree.ignore {"patterns":
  [string], "file"?: "gitignore" | "exclude"}` (`Access::Write`): appends the patterns to the root
  `.gitignore` (default) or to `.git/info/exclude` (ignored only in this clone, not committed).
  - Patterns: non-empty, no NUL/CR/LF, not only whitespace, not a comment (a leading `#` must be
    escaped) → otherwise `InvalidParams`. A pattern already present as a line is not added again.
    A pure helper (domain) builds the escaped, anchored pattern for the UI choices: one path
    (`/dir/name`), a folder (`/dir/`), an extension (`*.log`), escaping `\ * ? [ ! #` and trailing
    spaces as gitignore requires; tests with `git check-ignore` that the pattern matches exactly
    what it should.
  - Write: the file is created if missing; appended otherwise, adding the missing final newline
    first and keeping the file's line endings (CRLF if it uses them). A `.gitignore` that is a link,
    a directory or in a directory that is a link → `NotAllowed`. Atomic write (temporary file and
    rename, permissions kept, as `worktree.discard_lines`). No `confirm`: nothing is lost.
  - `JournalEntry` so `edit.undo` puts the exact old bytes back (or removes the file it created)
    only if the file still has exactly the bytes written (otherwise `UndoConflict`); redo the
    reverse. The old bytes stay reachable (blob in a backup ref or in the journal, as in S56).
  - Result: `{"file", "added": [pattern], "already": [pattern], "ignored": [path] (untracked files
    that became ignored), "tracked": [path] (tracked files matched: git keeps tracking them, a
    warning), "warnings", "status", ...journal}`.
  - Docs: new `impl-docs/git/ignore.md`, CLI example in `impl-docs/git/cli.md`, README.
  - UI: on an untracked file of the stage area, "Ignore" submenu: "This file", "All *.ext files",
    "Folder dir/" (each parent folder), and a choice ".gitignore (shared)" / "Only for me
    (.git/info/exclude)"; notice with Undo. The `.gitignore` change appears in the unstaged list.
- **Done when:** integration tests (new file, append without final newline, CRLF file, duplicate
  pattern, names with spaces/`#`/`!`/`*`/trailing space/non-UTF-8, exclude file, `.gitignore` as a
  link refused, tracked file matched → warning, undo/redo, file changed before undo) and on the
  `MemoryBackend`; `safety-reviewer` review; CI green.
- **Status:** done; `safety-reviewer` review done (a pattern followed by a negation is appended
  again, a tracked `.gitignore` missing from disk is refused, BOM ignored when comparing). UI: "Ignore" submenu in the context menu of an
  untracked file (`crates/ui/src/view/stage_view.rs`, `ignore_menu`), two headed sections
  ".gitignore (shared, committed)" and "Only for me (.git/info/exclude)" with the same entries;
  `crates/ui/src/ignore.rs` (choices, `IgnoreBox`, notice; tests in `ignore_tests.rs`), texts in
  `locales/*/ignore.ftl`. Engine: `worktree.ignore`, `GitIndex::ignore`/`restore_ignore`,
  `JournalEntry::ignore` (field `ignore`); pattern helpers in `crates/domain/src/git/ignore.rs`
  (`ignore_pattern`, `append_ignore_patterns`, `IgnorePattern` = bytes like `RepoPath`), types in
  `crates/engine/src/git/ignore.rs`, command in `crates/engine/src/builtin/ignore.rs`, `CliBackend`
  in `crates/git/src/backend/ignore.rs` with the atomic write in `atomic.rs`; tests in
  `crates/git/tests/ignore.rs`, `crates/engine/src/git/memory/ignore.rs`,
  `crates/engine/src/builtin/ignore.rs`. Docs: `impl-docs/git/ignore.md`.

### S58 — Squash merge
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer`
- **Goal:** `merge.start` has `no_ff` and `ff_only` but not squash: a feature branch cannot be
  brought in as one commit. Add `"squash"?: bool` to `merge.start` (with `no_ff`/`ff_only` →
  `InvalidParams`): `git merge --squash` of the resolved id, then one ordinary commit (one parent,
  HEAD) on the branch; the merged branch is not recorded as merged (the next merge of the same
  branch may conflict: said in the docs and in the UI).
  - Same refusals as a merge commit (detached HEAD, no commits, operation in progress, conflicted
    files, **any** change to tracked files, untracked/ignored files the merge would overwrite);
    `up_to_date` → nothing written. Explicit options against the configuration (`--no-ff` is
    meaningless with squash; `--no-commit`/`--squash` behaviour checked with `merge.ff`,
    `branch.<b>.mergeOptions`, `merge.autoStash`).
  - Message: `message`, otherwise `Squashed branch 'x'` (as `merge_source`, ` into <branch>`
    outside `main`/`master`) followed by a blank line and the subjects of the squashed commits
    (`* <subject>`, oldest first, at most 50 then `…`). The commit goes through `GitIndex::commit`
    (hooks and signing as `commit.create`). Backup `refs/project/backup/merge-...` of the branch,
    `JournalEntry` as for the concluded merge of `merge.start` (same undo/redo).
  - **Conflicts**: git leaves no `MERGE_HEAD`, so git itself has no "operation in progress".
    The squash stays in progress as a merge does, recorded by the engine in the git directory
    (`project-squash`: rev, branch, HEAD before, backup, message), valid only while HEAD is still
    there and `SQUASH_MSG` exists; `repo.operation` reports it (`operation: "Squash"`,
    `continue: "merge.continue"`, `abort: "merge.abort"`), `merge.continue` makes the single-parent
    commit, `merge.abort` restores index and worktree to HEAD with the same backup and `confirm`
    rules as today. Other commands refuse during it like during a merge. A stale record (HEAD
    moved from the terminal) is ignored and removed.
  - Result: as `merge.start`, `strategy: "squash"`, `in_progress`, `conflicts`.
  - Docs in `impl-docs/git/merge.md`, examples in `impl-docs/git/cli.md`, README.
  - UI: in the merge dialog a choice "Merge commit / Squash into one commit / Fast-forward only",
    with the editable message for squash and a one-line note that the branch will not appear
    merged; the in-progress banner handles "Squash".
- **Done when:** integration tests (squash of a diverged branch, of a branch ahead (no
  fast-forward: one commit), message default and custom, up to date, local changes refused,
  conflicts → in progress → continue, → abort with backup, HEAD moved from the terminal while in
  progress, hook that rejects the commit, `merge.ff=only` and `mergeOptions` in the config,
  undo/redo) and on the `MemoryBackend`; `safety-reviewer` review; CI green.
- **Status:** engine and backend done (`merge.start` `squash`, `Operation::Squash`, `SquashRecord`
  in `<git dir>/project-squash.json`, `merge.continue`/`merge.abort`/`repo.operation` for the
  squash; tests in `crates/git/tests/merge_squash.rs` and `merge_tests.rs`); UI done (branch and
  commit menus: "Merge into … with options…" opens a dialog with merge commit / squash into one
  commit / fast-forward only, the squash message (empty: the engine's default, said in the hint)
  and the note that the branch will not appear merged; squash notices; the panel shows "Squash"
  with "Continue squash…"/"Abort squash…" on `merge.continue`/`merge.abort` (`Kind::Squash`);
  `crates/ui/src/merge_start.rs`, tests in `merge_squash_tests.rs`); `safety-reviewer` review
  done (a leftover `SQUASH_MSG` is refused, the record holds a hash of the `SQUASH_MSG` git
  wrote, `merge.continue` with nothing staged points to `merge.abort`). UI choice: the quick "Merge into …" entry stays (fast-forward if enough); the old "… with a
  merge commit" entry is now the dialog's "Merge commit". Choices: the squash state is a new `Operation::Squash` in
  `Status::operation`, so every command refuses during it through the usual checks; a commit
  rejected by a hook or signing leaves the squash in progress (staged, `in_progress` with git's
  text); nothing to commit (changes already on the branch) → nothing written plus a warning;
  `commit.create` during a squash stays possible (one parent, journaled as a commit, no `amend`);
  the abort runs `git reset --merge`; the journal text reads `Merge of x into `b` (squash into one
  commit: …)`.

## Phase 8 — Gaps for everyday and larger projects

Analysis of 2026-10-31 (after 0.9.0), in order of usefulness over cost. Each command goes in the
file of its function in [git/](git/) before the code.

### S59 — Remotes: change URL and rename
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer`
- **Goal:** today a remote's URL can only be changed by removing and adding it again, which deletes
  its remote-tracking branches and the upstream of the local branches. Add (`Access::Write`):
  - `remote.set_url {"name", "url", "push"?: bool}`: `git remote set-url [--push] --end-of-options
    <name> <url>`; same URL checks as `remote.add` (no NUL/newline, a leading `-` refused, a
    `file://`/local path accepted); `push: true` sets only `remote.<name>.pushurl`. Unknown remote
    → `NotAllowed`. A URL equal to the current one → `changed: false`, nothing written.
  - `remote.rename {"name", "new_name"}`: `git remote rename --no-progress`; refused if `new_name`
    is not a valid remote name (`check-ref-format refs/remotes/<new>/x`) or already exists, and
    during an operation in progress. git moves `refs/remotes/<name>/*`, the fetch refspecs and
    `branch.<b>.remote`; afterwards verify that every upstream that pointed to `name` points to
    `new_name` (otherwise a warning listing them).
  - Both in the journal (old and new values in the `remote` entry, as `remote.add`/`remove`): undo
    restores the previous URL/name only if the current one is still the one written (otherwise
    `UndoConflict`).
  - Result: `{"remote", "url", "push_url", "changed", "warnings", "refs", ...journal}` /
    `{"from", "to", "moved_refs", "upstreams", "warnings", "refs", ...journal}`.
  - Docs in `impl-docs/git/remotes.md`, examples in `impl-docs/git/cli.md`, README.
  - UI: in the remote's "⋯" menu of the side panel, "Edit URL…" (fetch URL, optional separate push
    URL) and "Rename…", with the credentials note when switching between https and ssh.
- **Status:** engine and backend done (`remote.set_url`, `remote.rename` in
  `crates/engine/src/builtin/remotes.rs`, journal `RemoteChange` in `git/remote_edit.rs`,
  `GitRemotes::set_remote_url`/`rename_remote`; tests `builtin/remote_edit_tests.rs`,
  `crates/git/tests/remote_edit.rs`); UI done ("Edit URL…" and "Rename…" in the remote's "⋯"
  menu, `crates/ui/src/remote_edit.rs`: a masked URL is never prefilled, fetch and push URL as two
  `remote.set_url`, https/ssh credentials note; tests `remote_edit_tests.rs`); `safety-reviewer`
  review done (a rename to a name that upstreams or `pushDefault` still use is refused).
- **Done when:** integration tests (set fetch URL, push URL only, same URL, unknown remote, URL
  starting with `-`, rename with upstreams and tags, rename to an existing name, invalid name,
  rename with an operation in progress refused, undo/redo, URL changed from the terminal before
  undo) and on the `MemoryBackend`; `safety-reviewer` review; CI green.

### S60 — Open a file in the external editor
- [x] **Agent:** `egui-ui` (and the L7 app for the `Platform` implementation)
- **Goal:** there is no way to go from a changed file to the editor. Add `Platform::open_file(path)`
  (default: unsupported) implemented in the desktop app: the editor set in Settings → General
  ("External editor": a command line with `{file}`, run without a shell, arguments split as a
  `Vec` by a small quote-aware splitter, tested), otherwise the system's default application
  (`xdg-open`, `open`, `ShellExecute`). `$VISUAL`/`$EDITOR` are not used: they are often terminal
  editors, which would start with no terminal. The program is spawned detached, never waited on; a
  failure to start goes to the status bar (as "Open terminal here").
  - UI: "Open in editor" and "Show in file manager" (selects the file's folder) in the context menu
    of the files of the stage area, of a commit's file list and of the diff header; double click on
    a stage-area file keeps its current action. Disabled for a deleted file.
  - No repository write: no `safety-reviewer` review. Never pass the path through a shell; a path
    starting with `-` gets `./` in front.
- **Status:** done. `Platform::open_file(file, editor)` (`crates/engine/src/platform.rs`; the
  editor command line is passed by the UI from the settings), desktop implementation in
  `apps/project/src/launch.rs` (quote-aware `split_command`, `{file}` replaced or appended, the
  path always absolute so it never starts with `-`; missing file → error; `xdg-open`/`open`/
  `explorer` when blank). Setting `editor` in `crates/ui/src/settings.rs`, row in Settings →
  General. Menu entries `launch_entries` in `view/file_view.rs` (stage area, commit file list,
  diff header path), actions `tabs::Action::OpenFile`/`ShowFileFolder`, error in the status bar.
  Tests: splitter in `launch.rs`, settings round-trip, `file_menus_start_the_platform_on_the_absolute_path`
  in `tabs.rs`; tried on Xvfb with `cp {file} <scratch>` (screenshots `target/s60-*.png`).
- **Done when:** unit tests of the command-line splitter and of the menu wiring; tried on the
  desktop app on Xvfb with an editor command that writes a marker file; CI green.

### S61 — Search in the content of the changes (pickaxe)
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** `repo.search` finds commits by message, author and id, not by what they changed
  ("when did this function disappear?"). Add `"content"` to `in` (read-only), alone (it cannot be
  ANDed with the others by git: refuse the mix with `InvalidParams`):
  - literal text: `git log -S<text>` (commits that change the number of occurrences of the text;
    `-S` is literal by default); `"regex": true` uses `-G<regex>` (commits whose added or removed
    lines match, POSIX extended; an invalid regex → `InvalidParams` with git's text);
    `"ignore_case": true` adds `--regexp-ignore-case`, for `-G` only (`-S` has no such option).
  - Same `path`, `all`, `stashes`, `skip`, `limit` and result `{"ids", "total", "has_more"}` as
    today, but `total` is not computed for content (it would mean scanning the whole history: `null`,
    `has_more` from `limit + 1`).
  - Slow on big histories: the command runs in the background like the others and must be
    cancellable from the UI (the running search is dropped and its git process killed when a new one
    starts or the box is closed); document the cost in `impl-docs/git/reading.md`.
  - UI: in the search box a "Content" toggle (with "Regex" next to it), a spinner while it runs and
    "Stop".
- **Done when:** integration tests (text added, text removed, text only moved inside a file: not a
  match for `-S`, regex, invalid regex, path filter, `all`, non-UTF-8 text in the file, pagination)
  and on the `MemoryBackend` (a simple added/removed-count scan); UI test of the cancel; CI green.
- **Status:** engine and backend done (`"in": ["content"]` with `regex`/`ignore_case`, `total: null`,
  [git/reading.md](git/reading.md) "Content"); cancellation reuses `Executor::cancel` (the git process
  is killed). `ignore_case` also works with `-S` (git supports it since 2.10). UI done
  (`crates/ui/src/search.rs`): "Content", "Regex" and "Aa" toggles; content runs on Enter (no
  debounce), spinner and "Stop" while it runs; cancelled by a new search, "Stop", closing the bar,
  opening another repo, closing or hiding the tab; "N found" / "N+ found" when `total` is `null`;
  the invalid regex is shown in the bar. A log refresh does not run a content search again.

### S62 — Submodules: clone, update, open
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer`
- **Goal:** submodules are recognised (status, `[submodule]` badge in the diff, refused by the line
  operations) but cannot be set up or updated: after a clone they are empty, after a pull that
  moves them they stay "modified" with no way out but the terminal. Add:
  - `repo.clone` with `"submodules"?: bool` (`--recurse-submodules`; credentials of the submodule
    hosts go through the same askpass bridge).
  - `submodule.list {}` (read-only): path, name, URL, the commit recorded in HEAD/index, the commit
    checked out, state `uninitialized` / `in_sync` / `different_commit` / `local_changes` /
    `conflict` (from `git submodule status` and `status --porcelain=v2`), and whether its HEAD has
    commits not on any of its refs.
  - `submodule.update {"paths"?: [path], "init"?: bool}` (`Access::Write`): `git -c
    protocol.file.allow=user submodule update [--init] --no-recommend-shallow --checkout --
    <paths>`, never `--force`, `--remote`, `--merge` or `--rebase`. **Refused per submodule**
    (nothing run for it, listed in the result) when it has local changes or untracked files, an
    operation in progress inside it, or a HEAD with commits not reachable from its branches, tags
    or remote branches (they would be left behind on a detached HEAD); recursive submodules only
    with an explicit `"recursive": true`. No journal (the superproject's refs do not move); the
    submodule's previous HEAD is in the result and in a backup ref inside the submodule
    (`refs/project/backup/submodule-...`) when it was detached.
  - Docs: new `impl-docs/git/submodules.md`, `cli.md`, README.
  - UI: a "Submodules" section in the side panel (only when there are any) with the state, "Update",
    "Initialize and update", "Open in a new tab" (multi-repo tabs exist); "with submodules"
    checkbox in the clone dialog.
- **Done when:** integration tests on real repos with a submodule served from a local path
  (clone with and without, uninitialized → init, superproject pull that moves the submodule →
  `different_commit` → update, submodule with local changes refused, with commits not on a ref
  refused, nested submodule without `recursive`, path with spaces/non-UTF-8, URL starting with
  `-` refused) and on the `MemoryBackend`; `safety-reviewer` review; CI green.
- **Status:** engine and backend done ([git/submodules.md](git/submodules.md)): `submodule.list`,
  `submodule.update` (per-submodule refusals in `refused` with a `reason`, also `conflict`,
  `no_mapping`, `suspicious_url`, `not_initialized`; an already in-sync submodule is `unchanged`,
  never refused), `repo.clone` `"submodules"`. `-c protocol.file.allow=user` only when the user's
  configuration sets neither `protocol.file.allow` nor `protocol.allow` (their `always` stands; tests
  set it through `GIT_CONFIG_COUNT`). `recursive` re-applies the same checks level by level instead of
  `--recursive`. Review fixes: `-c submodule.recurse=false` on every git run (covers S62b's check
  for all checkout commands, test in `submodules.rs`), leftover `.git/modules/<name>` checked and
  backed up, `ignored_overwritten` and `changed_meanwhile` refusals, URLs masked. UI done
  (`crates/ui/src/submodule.rs`, `view/submodule_view.rs`): "Submodules" section only when there
  are any (state badge, tooltip with recorded/checked out commit, changes, untracked, operation,
  unreferenced, ignored files), "Update" / "Initialize and update" per row (off with the reason
  when the engine would refuse), "Update all" (with `init`), "Open in a new tab", "Show in file
  manager"; the update runs like the fetch (bar progress, "Stop", credential dialog), the notice
  has the counts and the refused ones with the engine's reason (also kept in the section), then
  status and list are read again. The list is read on open and Refresh, then with every status
  only if the repo has submodules or the status shows `.gitmodules` or a gitlink. "With
  submodules" in the clone dialog. `safety-reviewer` reviews done (the fixes above).

### S62b — Submodules out of date after checkout, pull and merge
- [x] **Agent:** `egui-ui` (engine only if a field is missing)
- **Goal:** after `branch.checkout`, `commit.checkout`, `remote.pull`, `merge.*`, `branch.reset` and
  `stash.*` the submodules whose recorded commit changed stay at the old one (we never pass
  `--recurse-submodules`, and `submodule.recurse` in the user's config must not change that
  silently: check that every command that checks out passes `--no-recurse-submodules` and
  document it). After those commands, if `submodule.list` reports `different_commit`, a notice
  "N submodules are not at the recorded commit" with "Update" (`submodule.update` of exactly
  those).
- **Done when:** UI tests on the `MemoryBackend` and an integration test that `submodule.recurse=true`
  does not make a checkout touch a submodule; CI green.
- **Status:** done. Engine part in S62 (`-c submodule.recurse=false` on every git run, tested).
  UI (`crates/ui/src/submodule.rs`, `view/submodule_view.rs`): after a successful
  `branch.checkout`, `commit.checkout`, `branch.reset`, `remote.pull`, `merge.*`, `stash.apply`/`pop`,
  `rebase.*`, `commit.cherry_pick`/`revert`, `cherry_pick.*`/`revert.*`, `edit.undo`/`redo`
  (`moves_submodules`) in a repo with submodules, the list kept at that moment is compared with a
  fresh `submodule.list`: the submodules now `different_commit` that were not on the same
  recorded/checked out pair before give the notice under the bar "N submodules are not at the
  recorded commit" (paths on hover), "Update" (`submodule.update` of exactly those, refusals as in
  S62) and "Not now"; later reads only drop from it the ones no longer behind. Tests in
  `submodule_tests.rs` (checkout that moves one, fetch gives none, the paths sent).

### S63 — Git LFS: verify and mark
- [x] **Agent:** `git-scenarios`, then `egui-ui`
- **Goal:** the app never bypasses filters or hooks, so with `git-lfs` installed clone, pull,
  push, stage and checkout should work as in the terminal; verify it and fix what does not. Install
  `git-lfs` in the devcontainer and in CI; scenarios with a local LFS server-less setup
  (`lfs.url` pointing to a file-based or `lfs.standalonetransferagent` local store) covering clone,
  stage, commit, push, pull, checkout, `worktree.discard`, `worktree.discard_lines` (must refuse an
  LFS file: its bytes do not round-trip), `stash`, the credential prompt for the LFS endpoint.
  - Domain/UI: a file whose `filter` attribute is `lfs` (`git check-attr filter -z --stdin`) gets an
    "LFS" badge in the stage area and the diff, and the diff shows "Stored in Git LFS (<size>)"
    instead of the pointer text; line operations hidden for it.
  - Without `git-lfs` installed and a repo that uses it: a notice once per repo ("this repository
    uses Git LFS: install git-lfs, otherwise files stay as pointers").
- **Done when:** the scenarios pass with git-lfs installed (skipped with a message when it is not);
  UI tests of the badge and the notice; CI green.
- **Status:** engine and scenarios done (`crates/git/tests/lfs.rs`, git-lfs in the devcontainer
  and in the `ci` and `git-versions` workflows). Clone, stage, commit, push, pull, checkout,
  `worktree.discard`, `stash` worked as they were; `index.stage_lines`/`unstage_lines` and
  `worktree.discard_lines` wrote broken pointers and now refuse an LFS file (`engine-lines-lfs`).
  Detection: `repo.lfs_paths {"paths"}` and `repo.lfs_status {}` → `{"used", "installed"}`
  ([reading.md](git/reading.md) "Git LFS"; `MemoryBackend::set_lfs` for UI tests). The credential
  prompt for an LFS endpoint is not covered (no LFS server). UI done (`crates/ui/src/lfs.rs`,
  `view/lfs_view.rs`, `locales/*/lfs.ftl`): `repo.lfs_status` on opening and "Refresh"; if `used`,
  one `repo.lfs_paths` per status with its paths, and for an open diff whose path is not known yet
  (commit diffs); answers cached in `LfsBox` (an error counts as "not LFS", no loop). "LFS" badge on
  the stage rows and in the diff bar; the diff of an LFS file shows "Stored in Git LFS (<size>)"
  (the pointer's `size` line, new side, old for a deleted file), no +/- counts, no hunk or line
  buttons (`lines::partial` = `Hidden`). `used && !installed`: the notice under the bar, once per
  repo per tab (= engine session), "Close" hides it. Tests: `crates/ui/src/lfs_tests.rs`.

### S64 — Worktrees (only if needed)
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer`
- **Goal:** today `git worktree list` is only read to refuse checking out a branch that is used
  elsewhere. Add `worktree.list {}` (path, branch or detached HEAD, locked, prunable),
  `worktree.add {"path", "branch"?: string, "new_branch"?: string, "start"?: rev}` (path absent or
  empty, as `repo.clone`; never `--force`) that then opens it in a new tab, and `worktree.remove
  {"path", "confirm": true}`: refused with changes or untracked files in it (or saved first with
  the `worktree.clean` backup), never the main worktree, never `--force`. The journal records the
  branch created by `add`.
  - UI: "Worktrees" in the side panel (only when there is more than one), "New worktree from this
    branch…" in the branch menu, "Open" and "Remove…".
- **Done when:** integration tests (add with an existing branch, with a new branch, branch already
  checked out elsewhere refused, path not empty refused, remove clean, remove with changes refused,
  locked worktree refused, main worktree refused, prunable entry) and on the `MemoryBackend`;
  `safety-reviewer` review; CI green.
- **Status:** engine and backend done ([git/worktrees.md](git/worktrees.md)): `worktree.list`,
  `worktree.add`, `worktree.remove` (ids distinct from `worktree.discard`/`clean`/`ignore`, which act
  on the working tree files). Remove refuses changes, untracked, **ignored** and
  assume-unchanged/skip-worktree files (no backup of them: git deletes ignored files silently),
  operations in progress, locked, main and current worktrees; a detached HEAD with commits on no
  ref is saved in `refs/project/backup/worktree-...`; a worktree whose folder is gone is removable.
  `new_branch` is created with `update-ref` before `git worktree add` (rolled back on failure) and
  journaled as `branch.create` (undo refused while checked out). Only git 2.30 options; `locked` /
  `prunable` read from the administrative folder for git < 2.31. Tests: `crates/git/tests/worktrees.rs`
  (also run with git 2.30.9), `builtin/worktrees.rs`. `safety-reviewer` review done: a path git
  still has an entry for is refused before anything is created; only "not found" means a folder is
  gone (an unreadable or unmounted one is never pruned); without `confirm`, `ConfirmRequired`. UI
  (`crates/ui/src/worktree.rs`, `view/worktree_view.rs`): "Worktrees" section when there is more
  than one (branch or detached, badges here/locked/missing; Open in a new tab, Show in file
  manager, Remove… with confirmation), "New worktree from this branch…" in the branch menu and
  "+" in the section header (folder with Browse…, existing branch / new branch / detached commit;
  opened in a new tab).

## Phase 9 — Reading diffs, recovery and investigation

Analysis of 2026-11-19 (after 0.12.0), in order of usefulness over cost. Each command goes in the
file of its function in [git/](git/) before the code. Not in this phase (to be analysed one by
one): image preview, patches (`format-patch` / `am`), search in the content of the files
(`git grep`), signature badges, external diff/merge tools, sparse checkout, hosting integration
(pull requests, avatars), update check.

### S65 — Git identity in the settings
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer`
- **Status:** engine, backend, CLI and MCP done (`config.identity`, `config.set_identity`,
  `EngineError::is_missing_identity`, docs in [git/config.md](git/config.md)), with the findings
  of the first safety review fixed: `previous` is the written file's own value (`previous_all`
  when a key had several), a key decided by an included file is refused before writing, the
  no-repo calls are detached from the repo around the current directory, MCP never writes the
  global file and takes `params` only as an object. UI done (`crates/ui/src/identity.rs`,
  Settings → "Git"): name and email for all repositories or only for the open one, read when
  the section is shown and written only by "Save" (`config.set_identity` with the fields that
  changed, the replaced values in the status bar), where git takes each value from, the local
  value that hides the global one, the environment variables that win; "Set name and email…"
  under the commit box, in the failure dialog of merge / cherry-pick / revert / pull and, for
  the commands whose error stays elsewhere ("Continue", rebase, stash, tag), in a failure
  dialog of its own; tried on Xvfb with an empty `HOME`. The review of the engine fixes and of
  the UI is still to do.
- **Goal:** without `user.name` / `user.email` the first commit fails and the app can only show
  git's output. Add:
  - `config.identity {}` (`Read`): for `name` and `email` the effective value and where it comes
    from: `{"name": {"value": string | null, "scope": "local" | "global" | "system" | "other" |
    null}, "email": {...}, "local": {"name", "email"}, "global": {"name", "email"}}`
    (`git config --show-scope`, git 2.26+; `other` = worktree, command line, an `include`d file
    keeps the scope of the file that includes it). Environment overrides (`GIT_AUTHOR_*`,
    `GIT_COMMITTER_*`, `EMAIL`) are listed in `"env": [names]` because they win over the
    configuration.
  - `config.set_identity {"scope": "local" | "global", "name"?: string, "email"?: string}`
    (`Access::Write`): one `git config --local|--global` per given key; an empty string unsets the
    key (`--unset-all`, absent is not an error); a key not given is not touched. Refused: NUL,
    newline, `<` or `>` in a value, a name made only of the characters git strips, both keys
    absent. `local` needs an open repo; `global` writes the user's global file (never `--system`,
    never `--file`) and works like `repo.clone` without an open repo. Result: the same object as
    `config.identity` plus `"previous": {"name", "email"}` (the values of that scope before the
    write) and `"changed": bool`; equal values write nothing. Not in the journal (no ref moves):
    the previous values are in the result and in the status message.
  - Docs in a new `impl-docs/git/config.md`, examples in `impl-docs/git/cli.md`, README.
  - UI: Settings → new "Git" section: name, email, "For all repositories" (global) / "Only for
    this repository" (local, shown with a repo open; says when a local value hides the global
    one), note when an environment variable overrides them. When `commit.create` (and the other
    commands that create a commit: merge, revert, cherry-pick, rebase, stash, annotated tag) fails
    because the identity is missing (git's "Please tell me who you are" / "empty ident"), the
    failure shows "Set name and email…" which opens that section; after saving, the commit dialog
    is as it was (message kept).
- **Done when:** integration tests (nothing set, global only, local over global, set local, set
  global with `HOME` in a temporary folder — never the real one — unset, same value, invalid
  values, `include`d file, env override listed, git 2.30) and on the `MemoryBackend`; UI tests of
  the section and of the failure → settings path; tried on Xvfb with an empty `HOME`;
  `safety-reviewer` review; CI green.

### S66 — Diff options: whitespace and context
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer` (the line commands change)
- **Done:** engine, backend and CLI (`"whitespace"`/`"context"` on the four `diff.*`, `"options"`
  and `"partial": false` in their results, `"context"` on the three line commands, which refuse a
  diff with whitespace ignored; `DiffOptions`, `GitRead::diff_with`, `file_digest_at`; docs in
  [git/reading.md](git/reading.md) "Diff options" and [git/stage.md](git/stage.md)). UI: the "⋯"
  options menu of the diff bar (`diff_view.rs`), the two settings `diff_whitespace` and
  `diff_context` (`settings.rs`, shared by every tab, the open diff read again when they change),
  the "Whitespace ignored" mark and the hunk and line buttons disabled with the reason, driven by
  the `partial` of the answer (`DiffDoc::partial`, `lines::Partial::WhitespaceIgnored`); the line
  commands are sent with the context and the digest of the diff shown. Tests in
  `crates/ui/src/diff_options_tests.rs`, `lines.rs`, `diff.rs`, `settings.rs`; tried on Xvfb at
  1200x760 and 760x520, in English and Italian. `safety-reviewer` review of the line commands: nothing
  blocking; from it, the reason `engine-lines-context-mismatch` when git places a change on other
  lines without context (repeated lines) and two more integration tests.
- **Goal:** a reindented file is unreadable and three lines of context are sometimes too few.
  - `diff.worktree`, `diff.index`, `diff.commit`, `diff.range` get `"whitespace"?: "show"
    (default) | "ignore_change" (`-b`) | "ignore_all" (`-w`)` and `"context"?: number (default 3,
    0..=100000; the UI's "whole file" is the maximum)`. The result says which options made it
    (`"options": {"whitespace", "context"}`).
  - Partial staging/unstaging/discarding (`index.stage_lines`, `index.unstage_lines`,
    `worktree.discard_lines`) work on the diff reread by the command: they get the same
    `"context"?` (the digest is checked against the diff with that context; the patch applied is
    equivalent whatever the context) and **refuse** a diff with whitespace ignored (the patch
    would not describe the real change): `diff.*` with `whitespace != "show"` returns
    `"partial": false` and no `digest`.
  - Docs in `impl-docs/git/reading.md` and `impl-docs/git/stage.md`, `cli.md`, README.
  - UI: an options menu in the diff header: "Ignore whitespace changes", "Ignore all
    whitespace", context 3 / 10 / 25 / whole file; kept in the settings (per app, not per repo);
    a visible mark in the header when whitespace is ignored, and the hunk/line buttons disabled
    with the reason ("show whitespace to stage by line"). Side by side and unified both follow.
- **Done when:** integration tests (indent-only change hidden by `-w` and by `-b`, context 0 and
  whole file, stage/unstage/discard by line with context ≠ 3 give the same index as with 3,
  line commands refused with whitespace ignored, CRLF file, git 2.30) and on the `MemoryBackend`;
  UI tests of the menu, of the persistence and of the disabled buttons; `safety-reviewer` review;
  CI green.

### S67 — Syntax colouring in the diff
- [x] **Agent:** `egui-ui`
- **Done:** `syntect` 5.3 with `default-features = false`, features `default-syntaxes` and
  `regex-fancy` (the Sublime grammars bundled in the crate, the pure-Rust `fancy-regex`: no
  oniguruma, no C; no themes, YAML or plist). New crates: `syntect`, `fancy-regex`, `bit-set`,
  `bit-vec` (MIT or MIT/Apache-2.0) and `bincode` 1.3.3 (MIT), which `syntect` always needs to
  read its grammar dump and which has an "unmaintained" advisory (RUSTSEC-2025-0141, no
  vulnerability): `cargo deny` needs a decision on it (not run here). Release binary 29.54 →
  31.52 MB (stripped 21.76 → 23.29 MB, +1.5 MB); window on screen after 105 ms before and 99 ms
  after (median of 9 on Xvfb): the grammars load in the first colouring job (1 ms, then each
  grammar compiles its regexes on first use). `crates/ui/src/syntax.rs`: the language from the
  file name (whole name, then extension), a synthetic theme that maps the scopes to six classes
  (keyword, string, comment, constant, function, type) coloured by `theme::code` for each theme;
  `Colours`, a slot filled line by line by a job (`Colours::job`, started by
  `Tab::start_colouring` on the tab shown through `Executor::spawn_view_job`), rows plain until
  their line is coloured, a frame asked every 100 ms, the job stops when its document is
  dropped. Each side of a hunk is its own sequence from a fresh state (context lines keep the
  new side's colours); blame and the three conflict panes one sequence each. Lines over 1 000
  bytes and documents over 2 MiB stay plain. Settings → General "Colour the code in diffs"
  (`colour_code`, on by default, also for saves from before). The dark word-diff tint went from
  alpha 110 to 80 (text on a changed word was 3.9:1, now 4.7:1); `code_colours_read_on_the_diff_backgrounds`
  checks every class at 4.5:1 on the panel, added and removed lines, blame bands and conflict
  panes, and 3:1 on a changed word, in both themes. Frame budget
  (`frame_budget_of_coloured_10_000_line_diffs`, ignored, release, a page scrolled per frame):
  10 000 pairs of code lines max 11.6 ms while colouring (median 0.8 ms; coloured in ~6.5 s),
  6 ms after; the 10 000 pairs of long lines of Q41 stay plain, max 10.3 ms. Speed: about
  4 000 lines a second (`colouring_speed`). Screenshots `target/shots/s67-*.png`.
- **Goal:** diffs are one colour per line kind. Colour the code by language (from the file name)
  in the unified and side-by-side diff, in the blame and in the conflict editor's read-only
  panes. Library chosen in the step after measuring (candidate: `syntect` with the pure-Rust
  regex engine, no C dependency; binary size and start-up time measured before and after,
  licences accepted by `cargo deny`). Rules: colouring never runs in the frame (background job
  per file, rows shown plain until ready, as the word diff after Q-steps); each side is coloured
  on its own sequence of lines (old lines and new lines), restarting at every hunk; files over a
  size limit and lines over a length limit stay plain; added/removed backgrounds and the word
  diff stay readable in both themes (contrast checked as in U65). Settings → General: "Colour
  the code in diffs" (on by default).
- **Done when:** unit tests (language from the name, a hunk coloured per side, limits, toggle);
  no frame over budget on the 10 000-line diff of the Q-step benchmark; screenshots on Xvfb in
  light and dark; CI green.

### S68 — Backups: list, recover and clean up
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer`
- **Goal:** `refs/project/backup/*` only grows and can be used only from the terminal. Add:
  - `backup.list {}` (`Read`): `[{"ref", "id", "kind" (from the name: `amend`, `undo`, `redo`,
    `index`, `pull`, `rebase`, `conflict`, `discard`, `worktree`, ...; unknown names → `other`),
    "created" (the time in the name, otherwise the commit date), "subject", "held_elsewhere":
    bool (reachable from a branch, a tag, a remote branch — not from a stash, another backup or
    an index backup's parent: those are volatile, §7), "in_journal": bool}]`, newest first.
  - `backup.delete {"refs": [string] | "older_than_days": number (>= 1), "confirm": true}`
    (`Access::Write`): only refs under `refs/project/backup/`, each deleted with `update-ref -d
    <ref> <expected id>` in one transaction. It is the one command that removes a backup instead
    of saving one: `confirm` is always required, backups named by an entry of the session journal
    (undo/redo still possible) are refused (`older_than_days` skips them and lists them in
    `"kept"`), and the result lists every deleted ref with its id (the objects stay until git's
    own gc, so the id still works for a while: said in the message, not promised).
  - Recovering needs no new write command: `branch.create` at the backup's id, `commit.checkout`,
    `diff.range`; index/discard/worktree backups (stash-like commits) are applied with
    `stash.apply {"rev"}` if that command accepts a commit id, otherwise that parameter is added
    here with the same rules as a stash.
  - Docs in a new `impl-docs/git/backup.md` (and the §7 note about the "future cleanup"
    updated), `cli.md`, README.
  - UI: File menu → "Backups…": list (kind, date, subject, "already on a branch" badge), the
    selected one shows its commit details and diff; "Create a branch here…", "Apply to the
    working tree…" (stash-like kinds), "Delete…", "Delete those older than 30 days…" with the
    count and the confirmation text saying what is lost for good.
- **Done when:** integration tests (list of every kind the app creates, held elsewhere / only by
  a stash, delete by name, by age, a ref outside the namespace refused, a ref moved since the
  list refused, journal-referenced backup kept, git 2.30) and on the `MemoryBackend`; UI tests;
  `safety-reviewer` review; CI green.
- **Done:** engine (`fd1f8bc`): `backup.list` (`Read`, `needs_session`: it reads the journal)
  gives `{ref, id, kind, created, subject, held_elsewhere, in_journal, stash_like}` newest first,
  `kind` from the name (28 kinds + `other`), `created` from the name or the commit date;
  `backup.delete` (`Write`, never journaled) takes `refs: [{ref, id}]` (the id seen in the list)
  or `older_than_days >= 1`, always wants `confirm` (`ConfirmRequired` says how many go, which
  hold commits found on no branch/tag/remote branch, how many are kept for the journal), refuses
  journal-named backups by name and keeps them by age (`kept`), deletes in one `git update-ref
  -z --stdin` transaction with the expected ids (moved or gone since listed → `NotAllowed`,
  nothing deleted) and returns the list re-read; `stash.apply {"rev"}` applies a stash-shaped
  backup with the stash rules (shape checked by the backend). Docs in `impl-docs/git/backup.md`,
  `stash.md`, `cli.md`, README; integration tests in `crates/git/tests/backups.rs` (every kind
  the app writes, held by branch/tag/remote vs stash only, by name, by age, outside the
  namespace, moved since listed, journal-referenced, symbolic ref, refusing hook, apply by id,
  non-stash shapes, odd names) and snapshot tests on the `MemoryBackend`. UI: File →
  "Backups…" shows them in place of the graph (`crate::backup`, `view/backup_view.rs`): rows
  with the kind on a badge (`tr!("backup-kind")`, a Fluent selector on the kind), subject, date
  (relative or absolute as the commit list), short id and the marks "on a branch", "Undo may need
  it" (reason on hover) and "can be applied"; Ctrl/Cmd+click selects more. The selected one
  takes the right panel (what saved it, ref, id, date, whether only it keeps the commit, the
  journal note) with its commit details and files, whose diff opens in the center ("< Backups"
  goes back; Esc closes the diff, then the view). "Create a branch here…" opens the branch
  dialog at the id (name `recovered-<id>`); "Apply to the working tree…" (stash-like only) a
  dialog with "Also restore the staged changes", then `stash.apply {"rev"}` through the stash
  code (same refusals and notices); "Delete…" (off with the reason for journal-named ones) and
  "Delete those older than 30 days… (n)" run without `confirm` first and show the engine's
  text in the red dialog (Cancel focused, click only), then `confirm: true`; a refusal (moved
  since listed) is shown with "Nothing deleted" and the list is read again. The list is re-read
  after every write while the view is open. Also: a refused stash apply/pop/drop no longer
  re-reads the journal, whose answer cleared the message from the status bar. Tests: 7 unit
  tests (`backup_tests.rs`) and the smoke test `the_backups_view_lists_recovers_and_deletes`;
  checked on Xvfb at 1200x760 and 760x520, English and Italian (`target/shots/s68-*.png`).
  `safety-reviewer` review: one blocker (the backup of a running rebase/squash merge was
  deletable) fixed with `in_operation` (from the rebase and squash records: refused by name,
  kept by age); also `older_than_days` + `confirm` now requires `expected`, the set the
  confirmation listed (`ConfirmRequired.expected`, JSON; a different set → nothing deleted; the
  UI sends back the list it showed), non-UTF-8 backup names skipped, an annotated tag's backup
  counted as lost (tag object held only by a tag on it), the confirmation says only this
  session's journal is checked; docs on gc pruning by object mtime. CLI and memory tests added.
  Re-check: in-operation backups of linked worktrees too (records of every worktree, an
  unreadable record fails list and delete).

### S69 — Files at a revision: browse, view, restore
- [x] **Agent:** `git-engine`, then `egui-ui`; `safety-reviewer`
- **Goal:** a commit shows only what it changed; there is no way to see the whole tree at that
  point or to get one old file back. Add:
  - `repo.tree {"rev": string, "path"?: path (a folder; without: the root)}` (`Read`): the
    entries of that folder, folders first: `{"name", "path", "kind": "file" | "dir" | "symlink" |
    "submodule", "mode", "size"?}` (`ls-tree -z --long`; one level per call).
  - `file.show {"rev": string, "path": path, "max_bytes"?: number (1 MiB)}` (`Read`): `{"path",
    "rev", "size", "binary": bool, "truncated": bool, "text"?: string, "lfs_pointer"?: bool}`
    (`cat-file`; no smudge filters, no LFS download).
  - `file.restore {"path": path, "rev": string, "confirm": true}` (`Access::Write`): writes the
    file as it was at `rev` in the **working tree only** (the index is not touched: the user
    stages it; `git restore --source=<rev> --worktree`, with the checkout filters). If the file
    has local changes or is untracked, they are saved first with the `worktree.discard` backup
    (no backup → no write). A path that does not exist at `rev` is refused (deleting is
    `worktree.discard`/`clean`); refused for a folder, a submodule, an unmerged path and during
    an operation in progress. Not in the journal (no ref moves); the backup is in the result.
  - Docs in `impl-docs/git/reading.md` (read commands) and `impl-docs/git/discard.md`
    (`file.restore`), `cli.md`, README.
  - UI: commit menu → "Browse the files of this commit": a tree in place of the changed-file
    list (lazy folders), a file opens read-only with "Blame" and "History" (S34) on it; in the
    commit's file list and in the file history, "Restore this version…" and "Restore the version
    before this commit…" (`rev^`; disabled for an added file), with the confirmation saying
    whether local changes will be saved in a backup.
- **Done when:** integration tests (tree of the root and of a folder, symlink and submodule
  entries, binary and truncated file, non-UTF-8 name, restore of a clean file, with local
  changes → backup, of a file deleted since, a path absent at `rev` refused, CRLF/filters, git
  2.30) and on the `MemoryBackend`; UI tests; `safety-reviewer` review; CI green.
- **Done:** engine (`a2ec6f0`): `repo.tree` (`Read`, one folder level via `ls-tree -z --long`,
  folders first, names as bytes), `file.show` (`Read`, the blob as stored via `cat-file`, 1 MiB by
  default and 16 MiB at most read from git, `binary` by git's NUL check, `lossy` for non-UTF-8,
  `lfs_pointer`) and `file.restore` (`Write`, worktree only, index untouched, checkout filters
  applied; modified, untracked and ignored files and bytes git would
  not write back saved first in `refs/project/backup/discard-...`, no backup no write; refused
  for a path missing, a folder or a submodule at `rev`, unmerged, an operation in progress, a
  submodule in the worktree, `--assume-unchanged`/`--skip-worktree`, something in the way; not
  journaled), on both backends with integration tests (git 2.30 too) and docs. UI: the commit
  menu's "Browse the files of this commit" (and "Changed files" | "All files" above the files
  of the details panel) shows the commit's tree in place of the changed files
  (`tree.rs`, `view/tree_view.rs`): virtualized rows, folders first, lazy folders (`repo.tree`
  the first time one opens, kept while the tree is on that commit; stale answers discarded and
  cancelled), icons for folder/open folder, file, link and submodule (`icons.ttf` rebuilt with
  four Phosphor glyphs), sizes and the submodule's commit. A file opens read-only in the
  center (`file.show`): line numbers, the S67 colours in a background job, notices for a binary
  file, a truncated one (1 MiB), a Git LFS pointer, a link and invalid UTF-8; "Blame", "File
  history" and "Restore this version…" on it, Esc closes it. "Restore this version…" and
  "Restore the version before this commit…" (`restore.rs`) in the menu of a commit's changed
  files (details, stash and backup panels) and of the history's entries: the version before is
  sent as the first parent's id (the commit the list compares to), at the old path for a
  rename; off with the reason for a file the commit deleted (this version), added or copied
  (before), a submodule, a root commit. Flow: `file.restore` without `confirm`, the engine's
  `ConfirmRequired` text (whether a backup is saved) in a red dialog with Cancel focused and
  Enter that never restores, then `"confirm": true`; the status bar names the backup and the
  status is re-read; a refusal stays in the dialog with the engine's reason. The engine exports
  the `repo.tree`/`file.show`/`file.restore` parameter and result types. Tests: 6 unit tests
  (`tree_tests.rs`), 4 (`restore_tests.rs`), smoke tests
  `the_commit_menu_browses_the_files_of_a_commit_and_opens_them_read_only` and
  `a_file_is_restored_as_in_a_commit_or_before_it_after_the_confirmation`; checked on Xvfb at
  1200x760 and 760x520, English and Italian (`target/shots/s69-*.png`). `safety-reviewer`
  review: nothing blocking; fixed: the file is no longer deleted before `git restore` (atomic
  write of the `cat-file --filters` bytes, temp file and rename), `index.lock` refused before the
  backup, the plan reads no file into memory (sizes, `hash-object` of the path, streamed
  comparisons) and runs checkout filters only where an attribute or `core.autocrlf` applies,
  `core.symlinks=false`/`core.fileMode=false` followed as git does, paths inside `.git` refused
  (`engine-file-restore-git-dir`), `MemoryBackend` in-the-way check aligned, docs and wording.
  Re-check of the new write path: one blocker, found by reading and fixed: with the write through
  `std::fs` instead of `git restore` a name committed elsewhere (`..\..\x.bat`, `C:\x`,
  `.git::$INDEX_ALLOCATION`, `.g\u{200C}it`) could, on Windows or HFS+, be written outside the
  repository or into `.git`; now `check_restore_path` ports git's `is_ntfs_dotgit`/`is_hfs_dotgit`
  and refuses `\`, control characters and (on Windows) `:` on every platform, before any backup,
  and the backend checks the joined path has only normal components (`engine-file-restore-bad-name`;
  discard, discard lines, conflict resolution and clean checked: their paths come from the index
  or from disk, not from a tree). Also fixed: the last check is repeated after the temporary file
  is written, right before the rename (a slow smudge filter no longer overwrites a save made
  meanwhile); the stray temporary file after a crash and the attributes a checkout does not keep
  (setuid/setgid, xattrs, ACLs, hard links) documented in `discard.md`.

### S70 — Bisect
- [x] **Agent:** `git-engine`, then `egui-ui`; `git-scenarios`; `safety-reviewer`
- **Goal:** a bisect in progress is only recognised (and everything else refused). Drive it:
  - `bisect.start {"bad"?: rev (HEAD), "good": [rev, ...] (at least one)}`, `bisect.mark
    {"mark": "good" | "bad" | "skip", "rev"?: rev (HEAD)}`, `bisect.reset {}` (back to the branch
    it started from), all `Access::Write` (they move HEAD); `bisect.status {}` (`Read`): `{"good":
    [id], "bad": id | null, "skipped": [id], "current": id, "remaining": number, "steps": number,
    "first_bad": id | null, "start": branch or id}`.
  - Never `--force`: a checkout that would overwrite local changes is git's refusal, shown with
    "Stash and retry" as for the other checkouts (U68). `start` is refused during any operation
    in progress; `reset` puts back the starting branch and is refused if git cannot (changes in
    the way). No journal entries (HEAD is detached on existing commits and `reset` restores it);
    undo/redo stay refused during the bisect, as today.
  - Docs in a new `impl-docs/git/bisect.md`, `cli.md`, README.
  - UI: commit menu "Bisect: start here as bad…" / "…as good…" (dialog with the other end);
    operation panel during the bisect: "N revisions left (about K steps)", "Good", "Bad", "Skip",
    "End bisect"; the graph marks good, bad, skipped and the current commit; at the end the
    first bad commit is selected and shown.
- **Done when:** integration tests (linear history, a merge, skip, the first bad found, local
  changes that block a step, reset from a detached start, a bisect started from the terminal
  read correctly, git 2.30) and on the `MemoryBackend`; UI tests of the panel; `safety-reviewer`
  review; CI green.
- **Done:** engine (`c101911`): `bisect.status {}` (`Read`, `null` without a bisect: terms,
  good, bad, skipped, current, remaining, steps, first_bad, first_bad_among, start, no_checkout,
  first_parent, paths), `bisect.start {"bad"?, "good": [...]}`, `bisect.mark {"mark", "rev"?}`,
  `bisect.reset {}` (`Write`, no `confirm`, no journal). Git keeps the bisect (marks through `git
  bisect`, continuable from the terminal, custom terms included); every step runs in git's
  no-checkout mode through a temporary `BISECT_HEAD` and the app checks out with the safe
  checkout of `commit.checkout`: a step that would overwrite local changes is `CheckoutConflict`
  and the mark is taken back; `stash.push` allowed during a bisect; `reset` saves the bisect's
  commits nothing else keeps. `MemoryBackend` models it (`bisect_from_terminal`). Docs in
  `impl-docs/git/bisect.md`, `cli.md`, README; integration tests in `crates/git/tests/bisect.rs`,
  scenarios (`8124a07`) in `crates/git/tests/bisect_scenarios.rs` (hooks path, submodules,
  sparse checkout, a deleted start branch, replay, races, 2,000 commits, autocrlf, a non-UTF-8
  start branch, a `BISECT_HEAD` left by a crash). Fixes from the safety review and the scenarios
  (engine): `refs/bisect/<bad>` no longer counts as keeping a detached HEAD and a replaced bad
  commit nothing else keeps is saved before the new bad mark (step result `backups`, additive);
  a leftover `BISECT_HEAD` is told from `--no-checkout` by `BISECT_LOG`; `BISECT_START` read as
  bytes (a non-UTF-8 start branch: `reset` refused, nothing changed); the undo of a refused mark
  is one `update-ref --stdin` transaction; `bisect.reset`'s `head` is HEAD re-read. UI (`crate::bisect`, `view/bisect_view.rs`): commit menu "Bisect: start here
  as bad…/good…" (dialog with the other end: tags, branches or ids, several good ones; "Refs…"
  fills it; refusals inline), during a bisect "Bisect: mark as good/bad/skipped" on any commit;
  the operation panel (in place of the merge banner) reads `bisect.status` once per status:
  revisions left and steps, the commit to test (a link), "Good", "Bad", "Skip", "End bisect",
  the terminal's own terms ("“old” (good)") and `--no-checkout`/`--first-parent`/paths; at the
  end the first bad commit (or the candidates when only skipped ones are left) is selected,
  "End bisect" alone. The graph marks good, bad, skipped, "to test" and "first bad" as badges
  before the refs. A step refused for local changes is a failure (`Source::Bisect`) with
  "Stash…" → "Stash and mark/start/end" (`Route::Bisect`; the retry's check expects the bisect
  for mark and reset). `merge-terminal-bisect` updated. Unit tests (`bisect_tests.rs`) and view
  tests (`bisect_view_tests.rs`). Safety re-review fixes: an interrupted step (`interrupted` in
  `bisect.status`) is checked out by a mark without `rev`, which marks nothing; terms whose refs
  overlap refused; the UI names every backup of a step. safety-reviewer review: done.

### S71 — Reflog
- [x] **Agent:** `git-engine`, then `egui-ui`
- **Goal:** a commit lost outside the app's journal (a reset from the terminal, a deleted
  branch) can be found only from the terminal. Add `repo.reflog {"ref"?: string (HEAD), "skip"?:
  number, "limit"?: number (200)}` (`Read`): `[{"selector" (`HEAD@{3}`), "id", "previous",
  "date", "action" (`commit`, `checkout`, `reset`, `rebase`, `pull`, ...), "message", "subject",
  "on_a_ref": bool}]` (`git log -g` with a NUL-separated format; a ref without a reflog → empty
  list). No write command: the entries use `branch.create`, `commit.checkout` and `branch.reset`.
  - Docs in `impl-docs/git/reading.md`, `cli.md`, README.
  - UI: View menu → "Reflog…" (of HEAD; a branch's from the branch menu): list with date, action,
    message, and a mark on the commits no ref holds any more; the selected entry shows the commit
    details and diff; "Create a branch here…", "Check out this commit", "Reset «branch» to
    here…".
- **Done when:** integration tests (commit, checkout, reset, rebase and amend entries, a branch's
  reflog, no reflog, paging, git 2.30) and on the `MemoryBackend` (which records the same moves);
  UI tests; CI green.
- **Done:** engine (`ba6debb`): `repo.reflog {"ref"?, "skip"?, "limit"? (200)}` (`Read`) gives
  `{"ref", "entries": [{selector, index, id, previous, date, action, message, subject,
  on_a_ref}], "has_more"}` newest first (an object, for the paging); `action` a stable kebab-case
  set read from the message (the app's `project: ` prefix dropped); `on_a_ref` with the rev-list
  rule of `backup.list` (HEAD, the stash and the backups do not count); a ref without a reflog,
  a tag or an unborn HEAD → empty, an unknown name → `UnknownRev`, a revision → `InvalidParams`.
  `CliBackend`: `reflog exists`, then `log --walk-reflogs` twice (index and entry time from
  `%gD`, re-read if the ref moved in between); `MemoryBackend` records per-ref reflogs for every
  write (`move_branch_outside` stands for the terminal). Docs in `impl-docs/git/reading.md`,
  `cli.md`, README; integration tests in `crates/git/tests/reflog.rs`. UI: View → "Reflog…"
  (HEAD's) and "Show reflog" in the menu of a local or remote branch show it in place of the
  graph, as the backups view (`crate::reflog`, `view/reflog_view.rs`): rows with the action on
  a badge coloured by group (`tr!("reflog-action")`), the message, date (relative or absolute as
  the setting), short id, selector and "not on any branch" (warning colour, tooltip: lost at
  gc) when `on_a_ref` is false; `show_rows`, "Load more" while `has_more`; "Refresh" and every
  write re-read from the newest as many entries as were loaded, the selection following its
  entry; Esc and "< Reflog" go back. The selected entry on the right: selector, id, previous,
  date, then the commit's details and files (diff in the center), and "Create a branch here…"
  (the branch dialog at the id, `branch.create`), "Check out this commit…" (the detached-HEAD
  confirmation, `commit.checkout`), "Reset «branch» to here…" (the reset dialog,
  `branch.reset`; off with the reason on another branch's reflog). Unit tests
  (`reflog_tests.rs`) and view tests (menu, branch menu, marks, paging, details, the three
  recoveries, empty reflog).
