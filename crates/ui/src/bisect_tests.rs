//! Bisect (S70) on a tab with the `MemoryBackend`: the start from the dialog (and its refusals
//! inline), the marks to the first bad commit (selected), skip, the end, a bisect started from
//! the terminal with its own terms, and "Stash and retry" for a step refused by local changes.

use super::*;
use crate::executor::Executor;
use crate::failure::Source;
use crate::stash;
use crate::test_util::oid;
use crate::{Action as A, RepoView};
use project_domain::{
    Change, ChangedFile, Commit, EntryKind, RepoPath, Signature, StatusEntry, TrackedInfo,
};
use project_engine::{Capabilities, MemoryBackend, MemoryOpener, Platform, Registry, Session};
use std::sync::Arc;

struct Inline;

impl Platform for Inline {
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }
    fn pick_folder(&self, on_done: project_engine::OnPicked) {
        on_done(Ok(None));
    }
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        job();
    }
}

fn sig(n: u64) -> Signature {
    Signature {
        name: "Ada".into(),
        email: "ada@example.com".into(),
        time: 1_700_000_000 + i64::try_from(n).unwrap() * 60,
        offset_min: 0,
    }
}

/// Commits `1`..=`n` in a line, each rewriting `f.txt` (blob `100 + i`); `main` at `n`.
pub(crate) fn linear(n: u64) -> MemoryBackend {
    let mut repo = MemoryBackend::new();
    repo.set_identity("Ada", "ada@example.com");
    for i in 1..=n {
        repo.set_blob(oid(100 + i), format!("{i}\n"));
        repo.insert_commit(Commit {
            id: oid(i),
            parents: (i > 1).then(|| oid(i - 1)).into_iter().collect(),
            author: sig(i),
            committer: sig(i),
            summary: format!("c{i}"),
            body: String::new(),
        });
        repo.set_changes(
            oid(i),
            vec![ChangedFile {
                path: RepoPath::from("f.txt"),
                change: if i > 1 {
                    Change::Modified
                } else {
                    Change::Added
                },
                original: None,
                score: None,
                old_mode: if i > 1 { 0o100644 } else { 0 },
                new_mode: 0o100644,
                old_oid: if i > 1 {
                    oid(99 + i)
                } else {
                    Oid::from_bytes([0; Oid::LEN])
                },
                new_oid: oid(100 + i),
            }],
        );
    }
    repo.set_branch("main", oid(n));
    repo.set_head_branch("main");
    repo
}

/// A local change to `f.txt` as committed in `n` (HEAD), which every commit rewrites.
pub(crate) fn dirty(repo: &mut MemoryBackend, n: u64) {
    repo.set_worktree_file("f.txt", "local\n");
    repo.set_entries(vec![StatusEntry {
        path: RepoPath::from("f.txt"),
        index: Change::Unmodified,
        worktree: Change::Modified,
        kind: EntryKind::Ordinary(TrackedInfo {
            submodule: None,
            mode_head: 0o100644,
            mode_index: 0o100644,
            mode_worktree: 0o100644,
            oid_head: oid(100 + n),
            oid_index: oid(100 + n),
        }),
    }]);
}

fn tab_with(repo: MemoryBackend) -> Tab {
    let mut opener = MemoryOpener::new();
    opener.insert("r", repo);
    let executor = Executor::new(
        Session::new(Arc::new(opener)),
        Registry::builtin(),
        Arc::new(Inline),
        Arc::new(|| {}),
    );
    let mut tab = Tab::new(0, executor);
    tab.open("r".to_owned());
    settle(&mut tab);
    tab
}

/// Waits for every answer, and asks what a frame asks after a new status.
fn settle(tab: &mut Tab) {
    loop {
        while tab.executor.is_busy() {
            tab.receive();
        }
        tab.request_operation();
        tab.request_bisect();
        if !tab.executor.is_busy() {
            break;
        }
    }
}

fn act(tab: &mut Tab, action: A) {
    tab.apply(action);
    settle(tab);
    repo_mut(tab).queue_failures();
}

fn repo(tab: &Tab) -> &RepoView {
    tab.repo.as_ref().expect("repo")
}

fn repo_mut(tab: &mut Tab) -> &mut RepoView {
    tab.repo.as_mut().expect("repo")
}

fn state(tab: &Tab) -> &BisectState {
    repo(tab).bisect.state().expect("a bisect")
}

fn mark(mark: BisectMark) -> A {
    A::Bisect(Action::Mark { mark, rev: None })
}

/// Starts from the commit menu of `bad` as bad, with `good` typed in the dialog.
fn start(tab: &mut Tab, bad: u64, good: &str) {
    act(
        tab,
        A::Bisect(Action::Open {
            side: Side::Bad,
            id: oid(bad),
            what: oid(bad).short(),
        }),
    );
    assert!(repo(tab).bisect.dialog().is_some());
    act(tab, A::Bisect(Action::Other(good.to_owned())));
    act(tab, A::Bisect(Action::Submit));
}

fn number(id: Oid) -> u64 {
    (1..100).find(|n| oid(*n) == id).expect("a test commit")
}

fn badges_of(tab: &Tab, n: u64) -> Vec<BisectBadge> {
    repo(tab)
        .labels
        .get(&oid(n))
        .into_iter()
        .flatten()
        .filter_map(|l| match l.kind {
            crate::graph::LabelKind::Bisect(b) => Some(b),
            _ => None,
        })
        .collect()
}

#[test]
fn a_bisect_started_from_the_menu_runs_to_the_first_bad_commit_and_ends() {
    use BisectBadge as B;
    let mut tab = tab_with(linear(8));
    start(&mut tab, 8, &oid(1).to_string());
    assert!(
        repo(&tab).bisect.dialog().is_none(),
        "{:?}",
        repo(&tab).bisect.dialog()
    );
    assert!(tab.error.is_empty(), "{}", tab.error);
    let s = state(&tab);
    assert_eq!((s.current, s.remaining, s.steps), (oid(4), 3, 2));
    assert_eq!(
        stage(s),
        Stage::Testing {
            remaining: 3,
            steps: 2
        }
    );
    assert_eq!(
        progress_text(s),
        "3 revisions left to test after this (about 2 steps)."
    );
    assert_eq!(repo(&tab).head, Head::Detached(oid(4)));
    assert!(tab.notice.starts_with("Bisect started."), "{}", tab.notice);
    // The commit to test is selected, and the graph marks the ends and it.
    assert_eq!(repo(&tab).shown_commit(), Some(oid(4)));
    assert_eq!(badges_of(&tab, 8), [B::Bad]);
    assert_eq!(badges_of(&tab, 1), [B::Good]);
    assert_eq!(badges_of(&tab, 4), [B::Current]);
    // The bisect labels come first in the row.
    assert!(matches!(
        repo(&tab).labels[&oid(4)][0].kind,
        crate::graph::LabelKind::Bisect(_)
    ));

    // Bad from 5 on: good at 4, then the steps until 5 is the only candidate.
    for _ in 0..5 {
        let s = state(&tab);
        if s.first_bad.is_some() {
            break;
        }
        let m = if number(s.current) >= 5 {
            BisectMark::Bad
        } else {
            BisectMark::Good
        };
        act(&mut tab, mark(m));
        assert!(tab.error.is_empty(), "{}", tab.error);
    }
    let s = state(&tab);
    assert_eq!(s.first_bad, Some(oid(5)));
    assert_eq!(stage(s), Stage::Found(oid(5)));
    // At the end the first bad commit is selected and marked.
    assert_eq!(repo(&tab).shown_commit(), Some(oid(5)));
    assert_eq!(badges_of(&tab, 5), [B::FirstBad]);
    assert!(
        tab.notice.contains("is the first bad commit"),
        "{}",
        tab.notice
    );

    // "End bisect": back on main, no marks left.
    act(&mut tab, A::Bisect(Action::Reset));
    assert!(tab.error.is_empty(), "{}", tab.error);
    assert!(repo(&tab).bisect.state().is_none());
    assert!(matches!(&repo(&tab).head, Head::Branch { name, .. } if name == "main"));
    assert!(badges_of(&tab, 5).is_empty());
    assert!(
        tab.notice.contains("back on main") && tab.notice.contains(&oid(5).short()),
        "{}",
        tab.notice
    );
}

#[test]
fn a_refused_start_stays_in_the_dialog_and_the_menu_is_off_during_a_bisect() {
    let mut tab = tab_with(linear(4));
    start(&mut tab, 4, "no-such-rev");
    let dialog = repo(&tab).bisect.dialog().expect("the dialog stays");
    assert!(dialog.error.is_some() && !dialog.sending);
    assert!(repo(&tab).bisect.state().is_none());
    // Nothing typed: nothing to send.
    act(&mut tab, A::Bisect(Action::Other("  ".to_owned())));
    assert!(!repo(&tab).bisect.dialog().unwrap().can_submit());
    act(&mut tab, A::Bisect(Action::CloseDialog));
    assert!(repo(&tab).bisect.dialog().is_none());

    // From a good commit: the bad one is HEAD unless changed.
    act(
        &mut tab,
        A::Bisect(Action::Open {
            side: Side::Good,
            id: oid(1),
            what: "c1".to_owned(),
        }),
    );
    assert_eq!(repo(&tab).bisect.dialog().unwrap().other, "HEAD");
    act(&mut tab, A::Bisect(Action::Submit));
    assert_eq!(state(&tab).bad, Some(oid(4)));
    assert_eq!(state(&tab).good, [oid(1)]);
    // During the bisect the start is off, with the reason.
    let blocked = start_blocked(&repo(&tab).head, repo(&tab).status.as_ref());
    assert!(blocked.is_some());
    act(
        &mut tab,
        A::Bisect(Action::Open {
            side: Side::Bad,
            id: oid(3),
            what: "c3".to_owned(),
        }),
    );
    assert!(repo(&tab).bisect.dialog().is_none());
}

#[test]
fn a_skip_can_leave_only_skipped_commits() {
    let mut tab = tab_with(linear(3));
    start(&mut tab, 3, &oid(1).to_string());
    assert_eq!(state(&tab).current, oid(2));
    act(&mut tab, mark(BisectMark::Skip));
    let s = state(&tab);
    assert_eq!(s.skipped, [oid(2)]);
    assert_eq!(stage(s), Stage::OnlySkipped(vec![oid(3), oid(2)]));
    assert!(progress_text(s).starts_with("Only skipped commits are left"));
    assert_eq!(
        badges_of(&tab, 2),
        [BisectBadge::Skip],
        "no commit to test any more"
    );
}

#[test]
fn a_bisect_started_from_the_terminal_is_read_with_its_terms_and_continued() {
    let mut backend = linear(8);
    backend.bisect_from_terminal("old", "new");
    let mut tab = tab_with(backend);
    let s = state(&tab).clone();
    assert!(custom_terms(&s));
    assert_eq!(button_text(&s, BisectMark::Good), "“old” (good)");
    assert_eq!(button_text(&s, BisectMark::Bad), "“new” (bad)");
    assert_eq!(stage(&s), Stage::NeedBad);
    assert_eq!(
        progress_text(&s),
        "Mark a commit new (one that has the problem)."
    );
    assert!(options_text(&s)[0].contains("“old” for good"));
    // "Bad" on HEAD (the commit to test), then "good" from the menu on commit 1.
    act(&mut tab, mark(BisectMark::Bad));
    assert_eq!(stage(state(&tab)), Stage::NeedGood);
    act(
        &mut tab,
        A::Bisect(Action::Mark {
            mark: BisectMark::Good,
            rev: Some(oid(1)),
        }),
    );
    assert!(tab.error.is_empty(), "{}", tab.error);
    let s = state(&tab);
    assert_eq!(
        (s.good.as_slice(), s.bad, s.current),
        (&[oid(1)][..], Some(oid(8)), oid(4))
    );
    assert!(tab.notice.contains("marked old"), "{}", tab.notice);
}

#[test]
fn a_step_refused_for_local_changes_goes_on_after_stash_and_retry() {
    let mut backend = linear(8);
    backend.bisect_from_terminal("good", "bad");
    dirty(&mut backend, 8);
    let mut tab = tab_with(backend);
    act(&mut tab, mark(BisectMark::Bad));
    act(
        &mut tab,
        A::Bisect(Action::Mark {
            mark: BisectMark::Good,
            rev: Some(oid(1)),
        }),
    );
    // Refused: nothing changed, the failure dialog offers the stash.
    let (source, failure) = repo_mut(&mut tab).failure().expect("the refusal");
    assert_eq!(source, Source::Bisect);
    assert!(failure.stash);
    assert!(
        failure.explanation.contains("f.txt"),
        "{}",
        failure.explanation
    );
    let retry = failure.retry.as_ref().expect("the retry");
    assert_eq!(retry.command(), "bisect.mark");
    assert_eq!(
        retry.params(),
        &json!({ "mark": "good", "rev": oid(1).to_string() })
    );
    assert!(state(&tab).good.is_empty());

    // "Stash…", then "Stash and mark": the stash, then the same mark.
    act(&mut tab, A::Stash(stash::Action::OpenAfter(source)));
    act(&mut tab, A::Stash(stash::Action::SubmitAndRetry));
    assert!(tab.error.is_empty(), "{}", tab.error);
    let s = state(&tab);
    assert_eq!((s.good.as_slice(), s.current), (&[oid(1)][..], oid(4)));
    assert_eq!(repo(&tab).stash.list().map_or(0, <[_]>::len), 1);
    assert!(
        tab.notice.starts_with("Changes stashed in stash@{0}."),
        "{}",
        tab.notice
    );
}

#[test]
fn undo_waits_for_the_end_of_the_bisect() {
    use crate::discard::UndoOp;
    let mut tab = tab_with(linear(4));
    // A journal entry to undo: a new branch.
    let start_at = crate::branch::Start {
        target: oid(2),
        label: "c2".to_owned(),
        remote: None,
        detail: None,
    };
    act(
        &mut tab,
        A::Branch(crate::branch::Action::NewBranch(
            start_at,
            "topic".to_owned(),
        )),
    );
    act(&mut tab, A::Branch(crate::branch::Action::SubmitName));
    assert!(crate::view::undo_enabled(repo(&tab), UndoOp::Undo, false));
    start(&mut tab, 4, &oid(1).to_string());
    assert_eq!(
        repo(&tab).status.as_ref().and_then(|s| s.operation),
        Some(Operation::Bisect)
    );
    assert!(!crate::view::undo_enabled(repo(&tab), UndoOp::Undo, false));
    act(&mut tab, A::Bisect(Action::Reset));
    assert!(crate::view::undo_enabled(repo(&tab), UndoOp::Undo, false));
}
