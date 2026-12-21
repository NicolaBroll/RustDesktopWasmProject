# Bisect (S70): the commit menu, the start dialog, the operation panel and the graph's marks
# (bisect.rs, view/bisect_view.rs). $term: the bisect's word for good or bad (good/bad
# translated, or the terms of a bisect started from the terminal: old/new...); $id: a short id.

bisect-word-good = good
bisect-word-bad = bad
bisect-word-skip = skipped
bisect-good = Good
bisect-bad = Bad
bisect-skip = Skip
bisect-good-term = “{ $term }” (good)
bisect-bad-term = “{ $term }” (bad)
bisect-good-hint = { $id } does not have the problem: mark it { $term } and test the next commit
bisect-bad-hint = { $id } has the problem: mark it { $term } and test the next commit
bisect-skip-hint = { $id } cannot be tested (it does not build, ...): skip it and test another commit
bisect-end = End bisect
bisect-end-hint = Puts HEAD back on { $start }, where the bisect started. Commits marked during the bisect that no branch or tag keeps are saved in a backup first
bisect-title = Bisect in progress
bisect-read-error = The bisect could not be read: { $error }
bisect-not-reloaded = the bisect could not be reloaded: { $error }
bisect-need-bad = Mark a commit { $term } (one that has the problem).
bisect-need-good = Mark a commit { $term } (one without the problem).
bisect-remaining = { $n ->
    [one] 1 revision left to test after this
   *[other] { $n } revisions left to test after this
} (about { $steps ->
    [one] 1 step
   *[other] { $steps } steps
}).
bisect-found = { $id } is the first { $term } commit.
bisect-only-skipped = Only skipped commits are left: the first bad commit is one of these { $n }:
bisect-current-label = Commit to test:
bisect-counts = Good commits: { $good } · skipped: { $skipped }
bisect-select-hint = Select { $id } in the graph
bisect-terms = This bisect was started from the terminal with its own terms: “{ $good }” for good, “{ $bad }” for bad.
bisect-no-checkout = Started with --no-checkout: HEAD does not move, the commit to test is in BISECT_HEAD.
bisect-first-parent = Only first parents are followed (--first-parent).
bisect-paths = Limited to: { $paths }
bisect-start-commit = commit { $id }
bisect-label-current = to test
bisect-label-first-bad = first { $term }
bisect-start-label = Starting a bisect
bisect-mark-label = Marking { $id } as { $mark }
bisect-reset-label = Ending the bisect
bisect-started = Bisect started. { $progress }
bisect-marked = { $id } marked { $mark }. { $progress }
bisect-step-done = Bisect step done
bisect-reset-done = Bisect ended: back on { $back }
bisect-reset-found = Bisect ended: back on { $back }. The first bad commit was { $id }
bisect-refused-title = Bisect step refused
bisect-refused = { $what } refused: { $error }
bisect-menu-start-bad = Bisect: start here as bad…
bisect-menu-start-good = Bisect: start here as good…
bisect-menu-start-bad-hint = { $id } has the problem: choose a commit without it, then mark the commits the app checks out until the first bad one is found
bisect-menu-start-good-hint = { $id } does not have the problem: choose a commit with it (HEAD by default), then mark the commits the app checks out
bisect-menu-operation = An operation is in progress (merge, rebase, bisect...): finish it first
bisect-menu-unborn = The branch has no commits yet
bisect-menu-mark = Bisect: mark as { $mark }
bisect-menu-mark-hint = Marks { $id } { $mark } in the bisect in progress
bisect-dialog-title = Start a bisect
bisect-dialog-bad-text = “{ $what }” has the problem (bad). The app checks out the commits in between, one at a time, and you mark each one good or bad until the first bad commit is found.
bisect-dialog-good-text = “{ $what }” does not have the problem (good). The app checks out the commits in between, one at a time, and you mark each one good or bad until the first bad commit is found.
bisect-dialog-good-field = A commit without the problem (good):
bisect-dialog-bad-field = A commit with the problem (bad):
bisect-dialog-good-hint = tag, branch or commit id
bisect-dialog-bad-hint = HEAD, tag, branch or commit id
bisect-dialog-pick = Refs…
bisect-dialog-note = Several good commits can be given, separated by spaces. Local changes stay as they are; a checkout that would overwrite them is refused.
bisect-start-button = Start bisect
