//! `bisect.*` on the `MemoryBackend`: a linear history and one with a merge walked to the first
//! bad commit, skips, a step refused for local changes (nothing changed, then the retry), the
//! reset to a branch and to a detached start, a bisect started from the terminal with its own
//! terms, the refusals (parameters, other operations, every other write and undo during the
//! bisect) and no journal entry.

use crate::GitRead;
use crate::builtin::snapshot_tests::{commit, opened_with, run};
use crate::test_util::oid;
use crate::{EngineError, MemoryBackend, Registry, Session};
use project_domain::{
    Change, Commit, EntryKind, Operation, RepoPath, Signature, StatusEntry, TrackedInfo,
};
use serde_json::{Value, json};

/// Commits `1`..=`n` in a line, each rewriting `f.txt`; `main` at `n`, HEAD on it.
fn linear(n: u64) -> MemoryBackend {
    let mut repo = MemoryBackend::new();
    repo.set_identity("Ada", "ada@example.com");
    for i in 1..=n {
        let before = (i > 1).then(|| format!("{}\n", i - 1));
        let after = format!("{i}\n");
        commit(
            &mut repo,
            i,
            (i > 1).then(|| i - 1),
            &format!("c{i}"),
            &[("f.txt", before.as_deref(), &after)],
        );
    }
    repo.set_branch("main", oid(n));
    repo.set_head_branch("main");
    repo
}

fn id(n: u64) -> String {
    oid(n).to_string()
}

/// The number of the commit `value` (an id of [`oid`]).
fn number(value: &Value) -> u64 {
    (1..100)
        .find(|n| value.as_str() == Some(&id(*n)))
        .unwrap_or_else(|| panic!("not a test commit: {value}"))
}

fn status(r: &Registry, s: &mut Session) -> Value {
    run(r, s, "bisect.status", json!({}))
}

fn err(r: &Registry, s: &mut Session, cmd: &str, params: Value) -> EngineError {
    r.run(cmd, s, params).unwrap_err()
}

/// Marks the current commit until the first bad one is found: bad if `is_bad` says so.
/// Returns the first bad commit and the commits tested.
fn walk(r: &Registry, s: &mut Session, is_bad: impl Fn(u64) -> bool) -> (u64, Vec<u64>) {
    let mut tested = Vec::new();
    for _ in 0..20 {
        let state = status(r, s);
        if !state["first_bad"].is_null() {
            return (number(&state["first_bad"]), tested);
        }
        let current = number(&state["current"]);
        tested.push(current);
        let mark = if is_bad(current) { "bad" } else { "good" };
        let out = run(r, s, "bisect.mark", json!({ "mark": mark }));
        assert_eq!(out["marked"], id(current));
        assert_eq!(out["bisect"], status(r, s));
    }
    panic!("the bisect did not end: {tested:?}");
}

#[test]
fn a_linear_history_is_bisected_to_the_first_bad_commit() {
    let (r, mut s) = opened_with(linear(8));
    let out = run(&r, &mut s, "bisect.start", json!({ "good": [id(1)] }));
    let state = &out["bisect"];
    assert_eq!(state["bad"], id(8));
    assert_eq!(state["good"], json!([id(1)]));
    assert_eq!(state["start"], json!({ "branch": "refs/heads/main" }));
    assert_eq!(state["terms"], json!({ "good": "good", "bad": "bad" }));
    // As git prints it for 7 candidates: "3 revisions left to test after this (roughly 2 steps)".
    assert_eq!(
        (state["remaining"].as_u64(), state["steps"].as_u64()),
        (Some(3), Some(2))
    );
    assert_eq!(state["current"], id(4));
    assert_eq!(out["status"]["head"], json!({ "Detached": id(4) }));
    assert_eq!(out["status"]["operation"], "Bisect");

    let (first_bad, tested) = walk(&r, &mut s, |n| n >= 5);
    assert_eq!(first_bad, 5);
    assert!(tested.len() <= 3, "{tested:?}");
    let state = status(&r, &mut s);
    assert_eq!(
        (state["remaining"].as_u64(), state["steps"].as_u64()),
        (Some(0), Some(0))
    );
    // No journal entry for any of it.
    assert!(!s.journal().unwrap().can_undo());

    let out = run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(out["head"], json!({ "branch": "refs/heads/main" }));
    assert_eq!(out["first_bad"], id(5));
    assert_eq!(out["status"]["operation"], Value::Null);
    assert_eq!(out["status"]["head"]["Branch"]["name"], "main");
    assert_eq!(status(&r, &mut s), Value::Null);
    assert!(!s.journal().unwrap().can_undo());
}

#[test]
fn a_history_with_a_merge_is_bisected() {
    // 1 - 2 - 3 ---- 5 (merge) - 6 (main)
    //  \            /
    //   4 (side) --
    let mut repo = MemoryBackend::new();
    repo.set_identity("Ada", "ada@example.com");
    commit(&mut repo, 1, None, "c1", &[("f.txt", None, "1\n")]);
    commit(
        &mut repo,
        2,
        Some(1),
        "c2",
        &[("f.txt", Some("1\n"), "2\n")],
    );
    commit(
        &mut repo,
        3,
        Some(2),
        "c3",
        &[("f.txt", Some("2\n"), "3\n")],
    );
    commit(&mut repo, 4, Some(1), "c4", &[("g.txt", None, "4\n")]);
    let sig = Signature {
        name: "Ada".into(),
        email: "ada@example.com".into(),
        time: 1_700_000_000,
        offset_min: 0,
    };
    repo.insert_commit(Commit {
        id: oid(5),
        parents: vec![oid(3), oid(4)],
        author: sig.clone(),
        committer: sig,
        summary: "merge".into(),
        body: String::new(),
    });
    commit(
        &mut repo,
        6,
        Some(5),
        "c6",
        &[("f.txt", Some("3\n"), "6\n")],
    );
    repo.set_branch("main", oid(6));
    repo.set_head_branch("main");
    let (r, mut s) = opened_with(repo);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "bad": "main", "good": [id(1)] }),
    );
    // The side commit 4 is the bad one: everything that reaches it is bad.
    let (first_bad, _) = walk(&r, &mut s, |n| [4, 5, 6].contains(&n));
    assert_eq!(first_bad, 4);
}

#[test]
fn a_skipped_commit_is_left_out_and_only_skipped_ones_end_the_bisect() {
    let (r, mut s) = opened_with(linear(8));
    run(&r, &mut s, "bisect.start", json!({ "good": [id(1)] }));
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "skip" }));
    assert_eq!(out["bisect"]["skipped"], json!([id(4)]));
    assert_ne!(out["bisect"]["current"], id(4));
    let (first_bad, tested) = walk(&r, &mut s, |n| n >= 6);
    assert_eq!(first_bad, 6);
    assert!(!tested.contains(&4));
    run(&r, &mut s, "bisect.reset", json!({}));

    // Bad at 3, good at 1: only 2 to test; skipped, the first bad is 2 or 3.
    let (r, mut s) = opened_with(linear(3));
    let out = run(&r, &mut s, "bisect.start", json!({ "good": [id(1)] }));
    assert_eq!(out["bisect"]["current"], id(2));
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "skip" }));
    let state = &out["bisect"];
    assert_eq!(state["first_bad"], Value::Null);
    assert_eq!(state["first_bad_among"], json!([id(3), id(2)]));
    assert_eq!(state["current"], id(2), "nothing else to check out");
}

/// A local change to `f.txt` (committed as `n` in HEAD), which every commit rewrites.
fn dirty(repo: &mut MemoryBackend, n: u64) {
    let committed = repo.show_commit(&id(n)).unwrap().files[0].new_oid;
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
            oid_head: committed,
            oid_index: committed,
        }),
    }]);
}

#[test]
fn a_step_refused_for_local_changes_changes_nothing_and_the_retry_goes_on() {
    let mut repo = linear(8);
    repo.bisect_from_terminal("good", "bad");
    dirty(&mut repo, 8);
    let (r, mut s) = opened_with(repo);
    // Only the bad end known: nothing to check out yet, the changes stay.
    run(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
    let before = status(&r, &mut s);
    let e = err(
        &r,
        &mut s,
        "bisect.mark",
        json!({ "mark": "good", "rev": id(1) }),
    );
    let EngineError::CheckoutConflict { files, .. } = &e else {
        panic!("{e}");
    };
    assert_eq!(files, &["f.txt"]);
    // The mark was taken back: the same bisect, HEAD where it was.
    assert_eq!(status(&r, &mut s), before);
    assert_eq!(before["good"], json!([]));
    // The stash is allowed during a bisect ("Stash and retry"); then the same command goes on.
    run(&r, &mut s, "stash.push", json!({}));
    let out = run(
        &r,
        &mut s,
        "bisect.mark",
        json!({ "mark": "good", "rev": id(1) }),
    );
    assert_eq!(out["bisect"]["good"], json!([id(1)]));
    assert_eq!(out["bisect"]["current"], id(4));
    // Applying it back waits for the end of the bisect.
    let e = err(&r, &mut s, "stash.pop", json!({}));
    assert!(matches!(e, EngineError::NotAllowed(_)), "{e}");

    // The start too: refused, no bisect left.
    let mut repo = linear(8);
    dirty(&mut repo, 8);
    let (r, mut s) = opened_with(repo);
    let e = err(&r, &mut s, "bisect.start", json!({ "good": [id(1)] }));
    assert!(matches!(e, EngineError::CheckoutConflict { .. }), "{e}");
    assert_eq!(status(&r, &mut s), Value::Null);
    let repo_status = run(&r, &mut s, "repo.status", json!({}));
    assert_eq!(repo_status["operation"], Value::Null);
    assert_eq!(repo_status["head"]["Branch"]["name"], "main");

    // And the reset: refused, the bisect goes on.
    let mut repo = linear(8);
    repo.bisect_from_terminal("good", "bad");
    repo.detach_head(oid(4));
    dirty(&mut repo, 4);
    let (r, mut s) = opened_with(repo);
    let e = err(&r, &mut s, "bisect.reset", json!({}));
    assert!(matches!(e, EngineError::CheckoutConflict { .. }), "{e}");
    assert_eq!(status(&r, &mut s)["current"], id(4));
    assert_eq!(
        status(&r, &mut s)["start"],
        json!({ "branch": "refs/heads/main" })
    );
}

#[test]
fn the_reset_goes_back_to_a_detached_start() {
    let mut repo = linear(8);
    repo.detach_head(oid(7));
    let (r, mut s) = opened_with(repo);
    let out = run(&r, &mut s, "bisect.start", json!({ "good": [id(2)] }));
    assert_eq!(out["bisect"]["start"], json!({ "detached": id(7) }));
    assert_eq!(out["bisect"]["bad"], id(7));
    run(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
    let out = run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(out["head"], json!({ "detached": id(7) }));
    assert_eq!(out["status"]["head"], json!({ "Detached": id(7) }));
    // Commits of the history: no backup of the detached HEAD.
    assert_eq!(out["backups"], json!([]));
}

#[test]
fn a_bisect_started_from_the_terminal_with_its_own_terms_is_read_and_continued() {
    let mut repo = linear(8);
    repo.bisect_from_terminal("old", "new");
    let (r, mut s) = opened_with(repo);
    let state = status(&r, &mut s);
    assert_eq!(state["terms"], json!({ "good": "old", "bad": "new" }));
    assert_eq!(state["bad"], Value::Null);
    assert_eq!(state["good"], json!([]));
    assert_eq!(state["current"], id(8));
    assert_eq!(state["remaining"], 0);
    // "bad" is the bisect's "new": HEAD stays until a good one is known.
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
    assert_eq!(out["bisect"]["bad"], id(8));
    assert_eq!(out["status"]["head"]["Branch"]["name"], "main");
    let out = run(
        &r,
        &mut s,
        "bisect.mark",
        json!({ "mark": "good", "rev": id(1) }),
    );
    assert_eq!(out["bisect"]["current"], id(4));

    // Terms git would read as options: refused, to finish from the terminal.
    let mut repo = linear(3);
    repo.bisect_from_terminal("-x", "new");
    let (r, mut s) = opened_with(repo);
    let e = err(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
    assert!(
        matches!(&e, EngineError::NotAllowed(m) if m.key() == "engine-bisect-terms"),
        "{e}"
    );
}

#[test]
fn wrong_parameters_are_refused_before_anything_changes() {
    let (r, mut s) = opened_with(linear(4));
    let invalid = |e: &EngineError, key: &str| matches!(e, EngineError::InvalidParams { reason, .. } if reason.key() == key);
    let e = err(&r, &mut s, "bisect.start", json!({ "good": [] }));
    assert!(invalid(&e, "engine-bisect-no-good"), "{e}");
    let e = err(&r, &mut s, "bisect.start", json!({ "good": ["nope"] }));
    assert!(invalid(&e, "engine-range-not-commit"), "{e}");
    let e = err(&r, &mut s, "bisect.start", json!({ "good": ["-x"] }));
    assert!(invalid(&e, "engine-range-not-commit"), "{e}");
    let e = err(&r, &mut s, "bisect.start", json!({ "good": [""] }));
    assert!(invalid(&e, "engine-bisect-empty-rev"), "{e}");
    let e = err(&r, &mut s, "bisect.start", json!({ "good": ["HEAD"] }));
    assert!(invalid(&e, "engine-bisect-both"), "{e}");
    let e = err(
        &r,
        &mut s,
        "bisect.start",
        json!({ "good": [id(1)], "x": 1 }),
    );
    assert!(invalid(&e, "engine-params"), "{e}");
    let e = err(&r, &mut s, "bisect.mark", json!({ "mark": "maybe" }));
    assert!(invalid(&e, "engine-params"), "{e}");
    assert_eq!(status(&r, &mut s), Value::Null);

    // Without a bisect.
    for cmd in ["bisect.mark", "bisect.reset"] {
        let params = if cmd == "bisect.mark" {
            json!({ "mark": "good" })
        } else {
            json!({})
        };
        let e = err(&r, &mut s, cmd, params);
        assert!(
            matches!(&e, EngineError::NotAllowed(m) if m.key() == "engine-merge-not-in-progress"),
            "{cmd}: {e}"
        );
    }

    // A branch without commits.
    let (r, mut s) = opened_with(MemoryBackend::new());
    let e = err(
        &r,
        &mut s,
        "bisect.start",
        json!({ "bad": id(1), "good": [id(1)] }),
    );
    assert!(matches!(e, EngineError::InvalidParams { .. }), "{e}");
}

#[test]
fn the_start_is_refused_during_another_operation_and_a_bisect() {
    for op in [
        Operation::Merge,
        Operation::Rebase,
        Operation::CherryPick,
        Operation::Bisect,
    ] {
        let mut repo = linear(4);
        repo.set_operation(Some(op));
        let (r, mut s) = opened_with(repo);
        let e = err(&r, &mut s, "bisect.start", json!({ "good": [id(1)] }));
        assert!(
            matches!(&e, EngineError::NotAllowed(m) if m.key() == "engine-operation-in-progress"),
            "{op:?}: {e}"
        );
    }
    // Mark and reset during another operation.
    let mut repo = linear(4);
    repo.set_operation(Some(Operation::Merge));
    let (r, mut s) = opened_with(repo);
    let e = err(&r, &mut s, "bisect.mark", json!({ "mark": "good" }));
    assert!(matches!(e, EngineError::NotAllowed(_)), "{e}");
}

#[test]
fn other_writes_and_undo_are_refused_during_the_bisect() {
    let mut repo = linear(8);
    repo.set_branch("other", oid(2));
    let (r, mut s) = opened_with(repo);
    // An entry to undo from before the bisect.
    run(&r, &mut s, "branch.create", json!({ "name": "x" }));
    run(&r, &mut s, "bisect.start", json!({ "good": [id(1)] }));
    let before = status(&r, &mut s);
    for (cmd, params) in [
        ("branch.checkout", json!({ "name": "other" })),
        ("commit.checkout", json!({ "rev": id(2) })),
        ("merge.start", json!({ "rev": "other" })),
        ("rebase.start", json!({ "base": id(1), "steps": [] })),
        ("edit.undo", json!({})),
        ("edit.redo", json!({})),
    ] {
        let e = err(&r, &mut s, cmd, params);
        assert!(matches!(e, EngineError::NotAllowed(_)), "{cmd}: {e}");
    }
    assert_eq!(status(&r, &mut s), before);
    // After the reset, the undo of the earlier entry works again.
    run(&r, &mut s, "bisect.reset", json!({}));
    run(&r, &mut s, "edit.undo", json!({}));
}

#[test]
fn the_reset_saves_the_bisect_commits_nothing_else_keeps() {
    // 9 is a child of 4 on no branch (a commit made during the bisect, or one given by id).
    let mut repo = linear(8);
    commit(
        &mut repo,
        9,
        Some(4),
        "c9",
        &[("f.txt", Some("4\n"), "9\n")],
    );
    let (r, mut s) = opened_with(repo);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "bad": id(9), "good": [id(1)] }),
    );
    let out = run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(out["backups"], json!(["refs/project/backup/detached-1"]));
    assert_eq!(
        out["warnings"][0]["key"], "engine-bisect-saved",
        "{}",
        out["warnings"]
    );
    let backups = run(&r, &mut s, "backup.list", json!({}));
    assert!(backups.to_string().contains(&id(9)), "{backups}");
}

#[test]
fn a_git_refusal_of_a_mark_takes_it_back() {
    let (r, mut s) = opened_with(linear(8));
    run(&r, &mut s, "bisect.start", json!({ "good": [id(1)] }));
    // A commit that is not a commit of the repo cannot be resolved: nothing changes.
    let before = status(&r, &mut s);
    let e = err(
        &r,
        &mut s,
        "bisect.mark",
        json!({ "mark": "bad", "rev": "nope" }),
    );
    assert!(matches!(e, EngineError::InvalidParams { .. }), "{e}");
    assert_eq!(status(&r, &mut s), before);
}

/// `linear(8)` and 9, a child of 4 on no branch, then a bisect started from the terminal on
/// `main` with HEAD detached on 9 (a fix made during the bisect).
fn with_fix_on_detached_head() -> MemoryBackend {
    let mut repo = linear(8);
    commit(
        &mut repo,
        9,
        Some(4),
        "c9",
        &[("f.txt", Some("4\n"), "9\n")],
    );
    repo.bisect_from_terminal("good", "bad");
    repo.detach_head(oid(9));
    repo
}

#[test]
fn a_commit_marked_bad_and_then_replaced_by_another_bad_mark_is_never_lost() {
    let (r, mut s) = opened_with(with_fix_on_detached_head());
    run(
        &r,
        &mut s,
        "bisect.mark",
        json!({ "mark": "good", "rev": id(1) }),
    );
    // The fix marked bad: `refs/bisect/bad` does not keep it, the step that leaves it saves it.
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
    assert_eq!(out["marked"], id(9));
    assert_eq!(out["backup"], "refs/project/backup/detached-1");
    assert_eq!(out["backups"], json!(["refs/project/backup/detached-1"]));
    // Another bad mark replaces it: already saved, no second backup, nor at the reset.
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
    assert_eq!(out["backups"], Value::Null, "{out}");
    let out = run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(out["backups"], json!([]), "{out}");
    assert_eq!(out["head"], json!({ "branch": "refs/heads/main" }));
    let backups = run(&r, &mut s, "backup.list", json!({}));
    assert!(backups.to_string().contains(&id(9)), "{backups}");
}

#[test]
fn a_bad_commit_given_by_id_that_nothing_keeps_is_saved_before_a_new_bad_mark() {
    let mut repo = linear(8);
    commit(
        &mut repo,
        9,
        Some(4),
        "c9",
        &[("f.txt", Some("4\n"), "9\n")],
    );
    let (r, mut s) = opened_with(repo);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "bad": id(9), "good": [id(1)] }),
    );
    let out = run(
        &r,
        &mut s,
        "bisect.mark",
        json!({ "mark": "bad", "rev": id(2) }),
    );
    assert_eq!(out["backups"], json!(["refs/project/backup/detached-1"]));
    assert_eq!(out["warnings"][0]["key"], "engine-bisect-bad-saved");
    // The same bad commit again: nothing to save; the reset makes no second backup.
    let out = run(
        &r,
        &mut s,
        "bisect.mark",
        json!({ "mark": "bad", "rev": id(2) }),
    );
    assert_eq!(out["backups"], Value::Null, "{out}");
    let out = run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(out["backups"], json!([]), "{out}");
}

#[test]
fn terms_whose_refs_overlap_are_refused_before_anything_changes() {
    for (good, bad) in [
        ("old", "old-x"),
        ("new-x", "new"),
        ("skip-a", "b"),
        ("a", "skip-b"),
    ] {
        let mut repo = linear(8);
        repo.bisect_from_terminal(good, bad);
        let (r, mut s) = opened_with(repo);
        let before = status(&r, &mut s);
        let e = err(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
        let EngineError::NotAllowed(m) = &e else {
            panic!("{good}/{bad}: {e}");
        };
        assert_eq!(m.key(), "engine-bisect-terms-prefix", "{good}/{bad}");
        assert_eq!(status(&r, &mut s), before);
    }
    // Terms that only share a prefix without `-` are fine.
    let mut repo = linear(8);
    repo.bisect_from_terminal("old", "older");
    let (r, mut s) = opened_with(repo);
    run(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
}

#[test]
fn an_interrupted_step_is_checked_out_first_and_nothing_untested_is_marked() {
    // As after a crash: git chose 6, HEAD stayed on 8.
    let mut repo = linear(8);
    repo.bisect_from_terminal("good", "bad");
    repo.bisect_interrupted(oid(6));
    let (r, mut s) = opened_with(repo);
    let state = status(&r, &mut s);
    assert_eq!(state["interrupted"], true);
    assert_eq!(state["current"], id(6));
    // A mark without `rev`: only the checkout of 6, nothing marked.
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "good" }));
    assert_eq!(out["marked"], Value::Null);
    assert_eq!(out["warnings"][0]["key"], "engine-bisect-resumed");
    assert_eq!(out["bisect"]["good"], json!([]));
    assert_eq!(out["bisect"]["interrupted"], false);
    assert_eq!(out["bisect"]["current"], id(6));
    let repo_status = run(&r, &mut s, "repo.status", json!({}));
    assert_eq!(repo_status["head"]["Detached"], id(6));
    // Now the mark goes to 6, which is checked out.
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "good" }));
    assert_eq!(out["marked"], id(6));

    // Refused for local changes: nothing changed, still interrupted.
    let mut repo = linear(8);
    repo.bisect_from_terminal("good", "bad");
    repo.bisect_interrupted(oid(6));
    dirty(&mut repo, 8);
    let (r, mut s) = opened_with(repo);
    let before = status(&r, &mut s);
    let e = err(&r, &mut s, "bisect.mark", json!({ "mark": "good" }));
    assert!(matches!(e, EngineError::CheckoutConflict { .. }), "{e}");
    assert_eq!(status(&r, &mut s), before);
    // With an explicit `rev` the user names the commit: marked as asked.
    run(&r, &mut s, "stash.push", json!({}));
    let out = run(
        &r,
        &mut s,
        "bisect.mark",
        json!({ "mark": "bad", "rev": id(8) }),
    );
    assert_eq!(out["marked"], id(8));
    assert_eq!(out["bisect"]["interrupted"], false);
}
