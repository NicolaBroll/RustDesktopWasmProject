# Reflog: the view in place of the graph and the panel on the right (reflog.rs,
# view/reflog_view.rs). $action: the action as the engine names it (commit, reset, ...).

reflog-action = { $action ->
    [commit] Commit
    [amend] Amend
    [merge] Merge
    [checkout] Checkout
    [reset] Reset
    [rebase] Rebase
    [pull] Pull
    [cherry-pick] Cherry-pick
    [revert] Revert
    [branch] Branch
    [clone] Clone
    [fetch] Fetch
    [push] Push
    [stash] Stash
    [undo] Undo
    [redo] Redo
   *[other] Other
}
reflog-date-unknown = Date unknown
reflog-date-utc = { $date } (UTC)
reflog-title = Reflog of { $name }
reflog-count = { $n ->
    [one] 1 entry
   *[other] { $n } entries
}
reflog-count-more = { $n } entries loaded, more below
reflog-intro = Every position { $name } took, newest first, also those set from the terminal or by other tools. A commit no branch holds any more can be found here and recovered.
reflog-close = Close
reflog-close-hint = Back to the graph (Esc)
reflog-refresh = Refresh
reflog-refresh-hint = Read the reflog again
reflog-error = The reflog could not be read: { $error }
reflog-loading = Reading the reflog…
reflog-empty = No entries: git keeps no reflog for { $name }.
reflog-empty-hint = A tag, a branch without commits or a reflog that was expired has none; a deleted branch loses its reflog (its commits may still be in HEAD's).
reflog-more = Load more
reflog-more-hint = Read the next { $n } older entries
reflog-more-loading = Reading older entries…
reflog-off-ref = not on any branch
reflog-off-ref-hint = No branch, tag or remote branch holds this commit: git's garbage collection removes it once the reflog entry expires (by default after 30 days). Create a branch here to keep it.
reflog-on-ref = Its commit is on a branch, a tag or a remote branch.
reflog-off-ref-long = No branch holds this commit any more: it may be lost at the next garbage collection.
reflog-pick = Select an entry to see its commit
reflog-field-selector = Entry
reflog-field-id = Commit
reflog-field-previous = Before
reflog-field-date = Moved
reflog-field-message = Message
reflog-previous-none = (the ref was created here)
reflog-commit-loading = Reading the commit…
reflog-commit-error = The commit could not be read: { $error }
reflog-retry = Retry
reflog-new-branch = Create a branch here…
reflog-new-branch-hint = A new branch at { $id }: the commit is kept by a branch
reflog-reset-other = Reset “{ $branch }” to here…
reflog-reset-not-current = Only the current branch can be reset: “{ $branch }” is not checked out, check it out first
