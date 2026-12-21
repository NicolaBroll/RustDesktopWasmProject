//! Integration tests of `bisect.*` (S70) with the `CliBackend` on temporary repos: a linear
//! history and one with a merge walked to the first bad commit, skips (and only skipped commits
//! left), a step refused for local changes or for an ignored file the next commit brings (git's
//! refusal, nothing changed: refs, log, HEAD, files; then the retry after `stash.push`), a reset
//! to a branch and to a detached start and one refused, bisects started from the terminal (own
//! terms, paths, `--no-checkout`) read by `bisect.status` and continued, a failing
//! `post-checkout` hook, the refusals during and of other operations, a linked worktree.
//! Every `git bisect` subcommand used exists in git 2.30 (`start`, `bad`/`good`/<term>, `skip`,
//! `reset`, `--no-checkout`, `--term-old/--term-new`).

mod common;

use common::{Repo, repo_with_merge_conflict};
use project_domain::Oid;
use project_engine::{EngineError, Registry, Session};
use serde_json::{Value, json};
use std::sync::Arc;

fn open_path(path: &str) -> (Registry, Session) {
    let r = Registry::builtin();
    let mut s = Session::new(Arc::new(Repo::opener()));
    r.run("repo.open", &mut s, json!({ "path": path })).unwrap();
    (r, s)
}

fn open(repo: &Repo) -> (Registry, Session) {
    open_path(repo.path_str())
}

fn run(r: &Registry, s: &mut Session, id: &str, params: Value) -> Value {
    r.run(id, s, params).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn err(r: &Registry, s: &mut Session, id: &str, params: Value) -> EngineError {
    r.run(id, s, params).unwrap_err()
}

fn status(r: &Registry, s: &mut Session) -> Value {
    run(r, s, "bisect.status", json!({}))
}

/// Commits `c1`..`cn` in a line on `main`, each writing `f.txt` = `n`; the ids in order.
fn linear(repo: &Repo, n: usize) -> Vec<Oid> {
    (1..=n)
        .map(|i| repo.commit_file("f.txt", &format!("{i}\n"), &format!("c{i}")))
        .collect()
}

/// The subject (`c3`) of the commit `id` (a JSON string).
fn subject(repo: &Repo, id: &Value) -> String {
    repo.git(&["log", "-1", "--format=%s", id.as_str().unwrap()])
}

/// The number of `cN`.
fn number(repo: &Repo, id: &Value) -> usize {
    subject(repo, id)[1..].parse().unwrap()
}

/// What git keeps of the bisect: refs, log, HEAD.
fn git_state(repo: &Repo) -> (String, String, String) {
    (
        repo.git(&["for-each-ref", "refs/bisect/"]),
        std::fs::read_to_string(repo.path().join(".git/BISECT_LOG")).unwrap_or_default(),
        repo.git(&["rev-parse", "HEAD"]),
    )
}

/// Marks the current commit (bad if `is_bad`) until the first bad commit is found; it and the
/// commits tested.
fn walk(
    repo: &Repo,
    r: &Registry,
    s: &mut Session,
    is_bad: impl Fn(&Value) -> bool,
) -> (Value, Vec<String>) {
    let mut tested = Vec::new();
    for _ in 0..20 {
        let state = status(r, s);
        if !state["first_bad"].is_null() {
            return (state["first_bad"].clone(), tested);
        }
        let current = state["current"].clone();
        // HEAD is the commit to test, and no `BISECT_HEAD` is left between commands.
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), current.as_str().unwrap());
        assert!(!repo.path().join(".git/BISECT_HEAD").exists());
        tested.push(subject(repo, &current));
        let mark = if is_bad(&current) { "bad" } else { "good" };
        let out = run(r, s, "bisect.mark", json!({ "mark": mark }));
        assert_eq!(out["marked"], current);
        assert_eq!(out["bisect"], status(r, s));
    }
    panic!("the bisect did not end: {tested:?}");
}

#[test]
fn a_linear_history_is_bisected_to_the_first_bad_commit_and_reset_to_the_branch() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    let (r, mut s) = open(&repo);
    let out = run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "good": [ids[0].to_string()] }),
    );
    let state = &out["bisect"];
    assert_eq!(state["bad"], ids[7].to_string());
    assert_eq!(state["good"], json!([ids[0].to_string()]));
    assert_eq!(state["start"], json!({ "branch": "refs/heads/main" }));
    assert_eq!(state["terms"], json!({ "good": "good", "bad": "bad" }));
    // git: "Bisecting: 3 revisions left to test after this (roughly 2 steps)", at c4.
    assert_eq!(
        (state["remaining"].as_u64(), state["steps"].as_u64()),
        (Some(3), Some(2))
    );
    assert_eq!(subject(&repo, &state["current"]), "c4");
    assert_eq!(out["status"]["operation"], "Bisect");
    // The log is git's, without `--no-checkout`: the terminal can replay it.
    let log = std::fs::read_to_string(repo.path().join(".git/BISECT_LOG")).unwrap();
    assert!(!log.contains("no-checkout"), "{log}");
    assert!(
        log.contains(&format!("git bisect good {}", ids[0])),
        "{log}"
    );

    let (first_bad, tested) = walk(&repo, &r, &mut s, |id| number(&repo, id) >= 5);
    assert_eq!(subject(&repo, &first_bad), "c5");
    assert!(tested.len() <= 3, "{tested:?}");
    let state = status(&r, &mut s);
    assert_eq!(
        (state["remaining"].as_u64(), state["steps"].as_u64()),
        (Some(0), Some(0))
    );
    // Git agrees (git 2.56 quotes the term: "is the first 'bad' commit").
    let out = repo.git_output(&["bisect", "bad", &ids[4].to_string()]);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains(&format!("{} is the first bad commit", ids[4]))
            || said.contains(&format!("{} is the first 'bad' commit", ids[4])),
        "{out:?}"
    );

    let out = run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(out["head"], json!({ "branch": "refs/heads/main" }));
    assert_eq!(out["first_bad"], ids[4].to_string());
    assert_eq!(out["backups"], json!([]));
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main");
    assert_eq!(repo.git(&["for-each-ref", "refs/bisect/"]), "");
    assert!(!repo.path().join(".git/BISECT_LOG").exists());
    assert!(!repo.path().join(".git/BISECT_START").exists());
    assert_eq!(status(&r, &mut s), Value::Null);
    // No journal entry: nothing to undo.
    assert!(!s.journal().unwrap().can_undo());
}

#[test]
fn a_history_with_a_merge_is_bisected() {
    // c1 - c2 - c3 - merge (c5) - c6 (main); c4 on `side` from c1 adds `bad.txt`.
    let repo = Repo::new();
    let c1 = repo.commit_file("f.txt", "1\n", "c1");
    repo.commit_file("f.txt", "2\n", "c2");
    repo.commit_file("f.txt", "3\n", "c3");
    repo.git(&["switch", "--quiet", "-c", "side", &c1.to_string()]);
    repo.commit_file("bad.txt", "bug\n", "c4");
    repo.checkout("main");
    repo.git(&["merge", "--quiet", "--no-ff", "-m", "c5", "side"]);
    repo.commit_file("f.txt", "6\n", "c6");
    let (r, mut s) = open(&repo);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "bad": "main", "good": [c1.to_string()] }),
    );
    let has_bug = |id: &Value| {
        let spec = format!("{}:bad.txt", id.as_str().unwrap());
        repo.git_output(&["cat-file", "-e", &spec]).status.success()
    };
    let (first_bad, _) = walk(&repo, &r, &mut s, has_bug);
    assert_eq!(subject(&repo, &first_bad), "c4");
    run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main");
}

#[test]
fn skipped_commits_are_left_out_and_only_skipped_ones_end_the_bisect() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    let (r, mut s) = open(&repo);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "good": [ids[0].to_string()] }),
    );
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "skip" }));
    assert_eq!(out["bisect"]["skipped"], json!([ids[3].to_string()]));
    assert_ne!(subject(&repo, &out["bisect"]["current"]), "c4");
    let (first_bad, tested) = walk(&repo, &r, &mut s, |id| number(&repo, id) >= 6);
    assert_eq!(subject(&repo, &first_bad), "c6");
    assert!(!tested.contains(&"c4".to_owned()));

    // Bad c3, good c1: only c2 to test, skipped. Git exits with 2 ("only 'skip'ped commits
    // left"): the mark stays, nothing else to check out.
    let repo = Repo::new();
    let ids = linear(&repo, 3);
    let (r, mut s) = open(&repo);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "good": [ids[0].to_string()] }),
    );
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "skip" }));
    let state = &out["bisect"];
    assert_eq!(state["first_bad"], Value::Null);
    assert_eq!(
        state["first_bad_among"],
        json!([ids[2].to_string(), ids[1].to_string()])
    );
    assert_eq!(state["current"], ids[1].to_string());
    assert_eq!(state["skipped"], json!([ids[1].to_string()]));
}

#[test]
fn local_changes_that_block_a_step_change_nothing_and_the_retry_goes_on_after_a_stash() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    let (r, mut s) = open(&repo);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "good": [ids[0].to_string()] }),
    );
    repo.write("f.txt", "local\n");
    let before = git_state(&repo);
    let shown = status(&r, &mut s);
    let e = err(&r, &mut s, "bisect.mark", json!({ "mark": "good" }));
    // As `commit.checkout` reports it: the UI offers "Stash and retry".
    let EngineError::CheckoutConflict { files, stderr, .. } = &e else {
        panic!("{e}");
    };
    assert_eq!(files, &["f.txt"]);
    assert!(stderr.contains("would be overwritten"), "{stderr}");
    // Nothing changed: refs, log, HEAD, the file, the bisect.
    assert_eq!(git_state(&repo), before);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("f.txt")).unwrap(),
        "local\n"
    );
    assert!(!repo.path().join(".git/BISECT_HEAD").exists());
    assert_eq!(status(&r, &mut s), shown);
    // The terminal sees the same bisect.
    assert!(
        repo.git(&["bisect", "log"])
            .ends_with(&format!("git bisect good {}", ids[0]))
    );

    run(&r, &mut s, "stash.push", json!({}));
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "good" }));
    assert_eq!(out["marked"], ids[3].to_string());
    assert_eq!(subject(&repo, &out["bisect"]["current"]), "c6");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), ids[5].to_string());
}

#[test]
fn an_ignored_file_the_next_commit_brings_is_not_overwritten() {
    // `gen.txt` is tracked from c3 on; at c2 it is an ignored local file.
    let repo = Repo::new();
    let c1 = repo.commit_file("f.txt", "1\n", "c1");
    let c2 = repo.commit_file("f.txt", "2\n", "c2");
    repo.commit_file("gen.txt", "tracked\n", "c3");
    for i in 4..=8 {
        repo.commit_file("f.txt", &format!("{i}\n"), &format!("c{i}"));
    }
    repo.detach(c2);
    std::fs::write(repo.path().join(".git/info/exclude"), "gen.txt\n").unwrap();
    repo.write("gen.txt", "precious\n");
    let (r, mut s) = open(&repo);
    // The first commit to test (c4, git's `checkout` would overwrite the ignored file).
    let e = err(
        &r,
        &mut s,
        "bisect.start",
        json!({ "bad": "main", "good": [c1.to_string()] }),
    );
    assert!(matches!(e, EngineError::CheckoutConflict { .. }), "{e}");
    assert_eq!(
        std::fs::read_to_string(repo.path().join("gen.txt")).unwrap(),
        "precious\n"
    );
    // No bisect left.
    assert_eq!(status(&r, &mut s), Value::Null);
    assert_eq!(repo.git(&["for-each-ref", "refs/bisect/"]), "");
    assert!(!repo.path().join(".git/BISECT_START").exists());
    assert!(!repo.path().join(".git/BISECT_HEAD").exists());
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), c2.to_string());
}

#[test]
fn the_reset_goes_back_to_a_detached_start_and_is_refused_with_changes_in_the_way() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    repo.detach(ids[6]);
    let (r, mut s) = open(&repo);
    let out = run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "good": [ids[1].to_string()] }),
    );
    assert_eq!(
        out["bisect"]["start"],
        json!({ "detached": ids[6].to_string() })
    );
    assert_eq!(out["bisect"]["bad"], ids[6].to_string());
    let current = out["bisect"]["current"].clone();
    assert_ne!(current, ids[6].to_string());

    // Changes in the way: refused, the bisect goes on.
    repo.write("f.txt", "local\n");
    let before = git_state(&repo);
    let e = err(&r, &mut s, "bisect.reset", json!({}));
    assert!(matches!(e, EngineError::CheckoutConflict { .. }), "{e}");
    assert_eq!(git_state(&repo), before);
    assert_eq!(status(&r, &mut s)["current"], current);
    repo.git(&["checkout", "--quiet", "--", "f.txt"]);

    let out = run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(out["head"], json!({ "detached": ids[6].to_string() }));
    // The start and the commits of the bisect are kept: no backup of the detached HEAD.
    assert_eq!(out["backups"], json!([]));
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), ids[6].to_string());
    assert_eq!(repo.git(&["for-each-ref", "refs/project/"]), "");
    assert_eq!(status(&r, &mut s), Value::Null);
}

#[test]
fn a_bisect_started_from_the_terminal_with_its_own_terms_is_read_and_continued() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    repo.git(&["bisect", "start", "--term-old=fixed", "--term-new=broken"]);
    repo.git(&["bisect", "broken"]);
    repo.git(&["bisect", "fixed", &ids[0].to_string()]);
    let (r, mut s) = open(&repo);
    let state = status(&r, &mut s);
    assert_eq!(state["terms"], json!({ "good": "fixed", "bad": "broken" }));
    assert_eq!(state["bad"], ids[7].to_string());
    assert_eq!(state["good"], json!([ids[0].to_string()]));
    assert_eq!(state["current"], ids[3].to_string());
    assert_eq!(
        (state["remaining"].as_u64(), state["steps"].as_u64()),
        (Some(3), Some(2))
    );
    assert_eq!(state["start"], json!({ "branch": "refs/heads/main" }));
    assert_eq!(state["no_checkout"], false);
    // "good" is this bisect's "fixed".
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "good" }));
    assert_eq!(subject(&repo, &out["bisect"]["current"]), "c6");
    assert!(
        repo.git(&["bisect", "log"])
            .contains(&format!("git bisect fixed {}", ids[3]))
    );
    // And the terminal goes on from there.
    repo.git(&["bisect", "broken"]);
    let state = status(&r, &mut s);
    assert_eq!(state["bad"], ids[5].to_string());
    run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main");
}

#[test]
fn a_terminal_bisect_with_paths_or_without_checkout_is_read_as_git_keeps_it() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    let (bad, good) = (ids[7].to_string(), ids[0].to_string());
    repo.git(&["bisect", "start", &bad, &good, "--", "f.txt", "a b"]);
    let (r, mut s) = open(&repo);
    let state = status(&r, &mut s);
    assert_eq!(state["paths"], json!(["f.txt", "a b"]));
    assert_eq!(
        (state["remaining"].as_u64(), state["steps"].as_u64()),
        (Some(3), Some(2))
    );
    run(&r, &mut s, "bisect.reset", json!({}));

    // `--no-checkout`: HEAD never moves, the steps move `BISECT_HEAD` (as git).
    repo.git(&["bisect", "start", "--no-checkout", &bad, &good]);
    let (r, mut s) = open(&repo);
    let state = status(&r, &mut s);
    assert_eq!(state["no_checkout"], true);
    assert_eq!(state["current"], ids[3].to_string());
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "good" }));
    assert_eq!(out["bisect"]["current"], ids[5].to_string());
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main");
    assert_eq!(repo.git(&["rev-parse", "BISECT_HEAD"]), ids[5].to_string());
    let out = run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(out["head"], json!({ "branch": "refs/heads/main" }));
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main");
    assert!(!repo.path().join(".git/BISECT_HEAD").exists());

    // A path named `--no-checkout` (after `--`) is not the option: a `BISECT_HEAD` there is
    // a step left unfinished, the commit to test is checked out at the next mark.
    repo.git(&[
        "bisect",
        "start",
        &bad,
        &good,
        "--",
        "--no-checkout",
        "f.txt",
    ]);
    let tested = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&[
        "update-ref",
        "--no-deref",
        "BISECT_HEAD",
        &ids[1].to_string(),
    ]);
    let (r, mut s) = open(&repo);
    let state = status(&r, &mut s);
    assert_eq!(state["no_checkout"], false);
    assert_eq!(state["current"], ids[1].to_string());
    assert_ne!(tested, ids[1].to_string());
    let out = run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(out["head"], json!({ "branch": "refs/heads/main" }));
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main");
    assert!(!repo.path().join(".git/BISECT_HEAD").exists());
}

#[test]
fn a_failing_post_checkout_hook_is_reported_and_the_step_counts() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    let (r, mut s) = open(&repo);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "good": [ids[0].to_string()] }),
    );
    let hook = repo.path().join(".git/hooks/post-checkout");
    std::fs::write(&hook, "#!/bin/sh\necho hook says no >&2\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "good" }));
    // HEAD moved: git reported the hook's error, the mark and the step stay.
    let warnings = out["warnings"].to_string();
    assert!(warnings.contains("hook says no"), "{warnings}");
    assert_eq!(out["bisect"]["good"].as_array().unwrap().len(), 2);
    assert_eq!(
        repo.git(&["rev-parse", "HEAD"]),
        out["bisect"]["current"].as_str().unwrap()
    );
}

#[test]
fn other_writes_and_undo_are_refused_during_the_bisect() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    repo.branch("other");
    let (r, mut s) = open(&repo);
    // A journal entry from before the bisect.
    run(&r, &mut s, "branch.create", json!({ "name": "x" }));
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "good": [ids[0].to_string()] }),
    );
    let before = git_state(&repo);
    for (id, params) in [
        ("bisect.start", json!({ "good": [ids[0].to_string()] })),
        ("branch.checkout", json!({ "name": "other" })),
        ("commit.checkout", json!({ "rev": ids[1].to_string() })),
        ("merge.start", json!({ "rev": "other" })),
        (
            "branch.reset",
            json!({ "target": ids[1].to_string(), "mode": "hard", "confirm": true }),
        ),
        ("edit.undo", json!({})),
        ("edit.redo", json!({})),
    ] {
        let e = err(&r, &mut s, id, params);
        assert!(matches!(e, EngineError::NotAllowed(_)), "{id}: {e}");
    }
    assert_eq!(git_state(&repo), before);
    // After the reset the earlier entry can be undone again.
    run(&r, &mut s, "bisect.reset", json!({}));
    run(&r, &mut s, "edit.undo", json!({}));
    assert_eq!(repo.git(&["branch", "--list", "x"]), "");
}

#[test]
fn the_start_is_refused_during_another_operation_and_with_wrong_revisions() {
    let repo = repo_with_merge_conflict();
    let (r, mut s) = open(&repo);
    let e = err(&r, &mut s, "bisect.start", json!({ "good": ["HEAD~1"] }));
    assert!(
        matches!(&e, EngineError::NotAllowed(m) if m.key() == "engine-operation-in-progress"),
        "{e}"
    );
    assert!(!repo.path().join(".git/BISECT_START").exists());

    let repo = Repo::new();
    let ids = linear(&repo, 3);
    let (r, mut s) = open(&repo);
    let invalid = |e: &EngineError| matches!(e, EngineError::InvalidParams { .. });
    for good in [
        json!([]),
        json!(["-x"]),
        json!(["--all"]),
        json!(["nope"]),
        json!(["HEAD"]),
    ] {
        let e = err(&r, &mut s, "bisect.start", json!({ "good": good }));
        assert!(invalid(&e), "{good}: {e}");
    }
    // A tree is not a commit.
    let tree = format!("{}^{{tree}}", ids[0]);
    let e = err(&r, &mut s, "bisect.start", json!({ "good": [tree] }));
    assert!(invalid(&e), "{e}");
    assert!(!repo.path().join(".git/BISECT_START").exists());
    for (id, params) in [
        ("bisect.mark", json!({ "mark": "good" })),
        ("bisect.reset", json!({})),
    ] {
        let e = err(&r, &mut s, id, params);
        assert!(matches!(e, EngineError::NotAllowed(_)), "{id}: {e}");
    }
    // A good commit that is not an ancestor of the bad one: git's refusal, no bisect left.
    let e = err(
        &r,
        &mut s,
        "bisect.start",
        json!({ "bad": ids[0].to_string(), "good": [ids[2].to_string()] }),
    );
    // Git 2.56 quotes the terms: "Some 'good' revs are not ancestors of the 'bad' rev."
    assert!(e.to_string().contains("not ancestors of the"), "{e}");
    assert!(!repo.path().join(".git/BISECT_START").exists());
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main");
}

#[test]
fn a_bisect_lives_in_its_worktree() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    let linked = repo.path().join("linked");
    let linked = linked.to_str().unwrap().to_owned();
    repo.git(&["worktree", "add", "--quiet", "-b", "wt", &linked, "main"]);
    let (r, mut s) = open_path(&linked);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "good": [ids[0].to_string()] }),
    );
    assert_eq!(
        status(&r, &mut s)["start"],
        json!({ "branch": "refs/heads/wt" })
    );
    // The main worktree has no bisect.
    let (r2, mut s2) = open(&repo);
    assert_eq!(status(&r2, &mut s2), Value::Null);
    assert_eq!(
        run(&r2, &mut s2, "repo.status", json!({}))["operation"],
        Value::Null
    );
    let (first_bad, _) = walk_in(&linked, &r, &mut s, |n| n >= 3);
    assert_eq!(first_bad, ids[2].to_string());
    run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(status(&r, &mut s), Value::Null);
    repo.git(&["worktree", "remove", "--force", &linked]);
}

/// [`walk`] for a worktree that is not a [`Repo`]: the subject read with `git -C`.
fn walk_in(
    dir: &str,
    r: &Registry,
    s: &mut Session,
    is_bad: impl Fn(usize) -> bool,
) -> (Value, usize) {
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .envs(common::GIT_ENV.iter().copied())
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    for steps in 0..20 {
        let state = status(r, s);
        if !state["first_bad"].is_null() {
            return (state["first_bad"].clone(), steps);
        }
        let current = state["current"].as_str().unwrap().to_owned();
        assert_eq!(git(&["rev-parse", "HEAD"]), current);
        let n: usize = git(&["log", "-1", "--format=%s", &current])[1..]
            .parse()
            .unwrap();
        let mark = if is_bad(n) { "bad" } else { "good" };
        run(r, s, "bisect.mark", json!({ "mark": mark }));
    }
    panic!("the bisect did not end");
}

#[test]
fn a_commit_made_during_the_bisect_is_saved_when_head_leaves_it() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    let (r, mut s) = open(&repo);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "good": [ids[0].to_string()] }),
    );
    // A fix tried from the terminal on the detached HEAD, then marked bad: `refs/bisect/bad`
    // does not count as keeping it (git replaces it at the next bad mark), so the step that
    // leaves it saves it.
    let fix = repo.commit_file("fix.txt", "try\n", "fix");
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
    assert_eq!(out["marked"], fix.to_string());
    let backup = out["backup"].as_str().expect("the fix saved").to_owned();
    assert!(
        backup.starts_with("refs/project/backup/detached-"),
        "{backup}"
    );
    assert_eq!(out["backups"], json!([&backup]));
    assert_eq!(repo.rev(&backup), fix);
    // The reset makes no second backup of it.
    let out = run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(out["backups"], json!([]), "{out}");
    assert_eq!(repo.rev(&backup), fix);
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main");
}

#[test]
fn a_commit_marked_bad_and_then_replaced_by_another_bad_mark_is_never_lost() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    let (r, mut s) = open(&repo);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "good": [ids[0].to_string()] }),
    );
    let fix = repo.commit_file("fix.txt", "try\n", "fix");
    run(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
    // Another bad mark: git replaces `refs/bisect/bad`, the fix stays saved.
    let current = status(&r, &mut s)["current"].clone();
    assert_ne!(current, fix.to_string());
    run(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
    assert_ne!(repo.rev("refs/bisect/bad"), fix);
    run(&r, &mut s, "bisect.reset", json!({}));
    let holders = repo.git(&["for-each-ref", "--contains", &fix.to_string()]);
    assert!(
        holders.contains("refs/project/backup/detached-"),
        "the fix is lost: {holders:?}"
    );
}

#[test]
fn a_bad_commit_given_by_id_that_nothing_keeps_is_saved_before_a_new_bad_mark() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    // `side`: a child of c4 on no branch (from the reflog, say), given as the bad commit.
    repo.git(&["checkout", "-q", "--detach", &ids[3].to_string()]);
    let side = repo.commit_file("side.txt", "x\n", "side");
    repo.git(&["checkout", "-q", "main"]);
    let (r, mut s) = open(&repo);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "bad": side.to_string(), "good": [ids[0].to_string()] }),
    );
    // A bad mark of c2 replaces `refs/bisect/bad`: `side` is saved first, with a warning.
    let out = run(
        &r,
        &mut s,
        "bisect.mark",
        json!({ "mark": "bad", "rev": ids[1].to_string() }),
    );
    let backups = out["backups"].as_array().unwrap();
    assert_eq!(backups.len(), 1, "{out}");
    let backup = backups[0].as_str().unwrap();
    assert_eq!(repo.rev(backup), side);
    assert!(
        out["warnings"]
            .to_string()
            .contains("engine-bisect-bad-saved"),
        "{out}"
    );
    // The same bad commit again: nothing to save.
    let out = run(
        &r,
        &mut s,
        "bisect.mark",
        json!({ "mark": "bad", "rev": ids[1].to_string() }),
    );
    assert_eq!(out["backups"], Value::Null, "{out}");
    run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(repo.rev(backup), side);
}

#[test]
fn a_refused_bad_mark_takes_the_backup_of_the_replaced_bad_commit_back() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    repo.git(&["checkout", "-q", "--detach", &ids[3].to_string()]);
    let side = repo.commit_file("side.txt", "x\n", "side");
    repo.git(&["checkout", "-q", "main"]);
    let (r, mut s) = open(&repo);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "bad": side.to_string(), "good": [ids[0].to_string()] }),
    );
    let before = git_state(&repo);
    let backups_before = repo.git(&["for-each-ref", "refs/project/backup/"]);
    // The good commit marked bad: git refuses, the mark and the backup are taken back.
    let e = err(
        &r,
        &mut s,
        "bisect.mark",
        json!({ "mark": "bad", "rev": ids[0].to_string() }),
    );
    assert!(
        matches!(
            e,
            EngineError::Git { .. } | EngineError::GitWithReason { .. }
        ),
        "{e}"
    );
    assert_eq!(git_state(&repo), before);
    assert_eq!(
        repo.git(&["for-each-ref", "refs/project/backup/"]),
        backups_before
    );
    assert_eq!(repo.rev("refs/bisect/bad"), side);
}

#[test]
fn a_mark_without_rev_after_an_interrupted_step_checks_out_first_and_marks_nothing() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    let (r, mut s) = open(&repo);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "good": [ids[0].to_string()] }),
    );
    let tested = repo.git(&["rev-parse", "HEAD"]);
    // As if the app died after git chose the next commit: `BISECT_HEAD` there, HEAD not moved.
    let next = ids[1].to_string();
    assert_ne!(next, tested);
    repo.git(&["update-ref", "--no-deref", "BISECT_HEAD", &next]);
    let state = status(&r, &mut s);
    assert_eq!(state["interrupted"], true);
    assert_eq!(state["no_checkout"], false);
    assert_eq!(state["current"], next.as_str());
    let refs = repo.git(&["for-each-ref", "refs/bisect/"]);
    // `good` without `rev`: `next` was never checked out, so it is checked out, not marked.
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "good" }));
    assert_eq!(out["marked"], Value::Null, "{out}");
    assert!(
        out["warnings"]
            .to_string()
            .contains("engine-bisect-resumed"),
        "{out}"
    );
    assert_eq!(repo.git(&["for-each-ref", "refs/bisect/"]), refs);
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), next);
    assert!(!repo.path().join(".git/BISECT_HEAD").exists());
    assert_eq!(out["bisect"]["interrupted"], false);
    assert_eq!(out["bisect"]["current"], next.as_str());
    // Now it is checked out: the same mark marks it.
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "good" }));
    assert_eq!(out["marked"], next.as_str());
    assert_eq!(
        repo.git(&["rev-parse", &format!("refs/bisect/good-{next}")]),
        next
    );
}

#[test]
fn a_git_refusal_of_a_mark_takes_it_back() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    let (r, mut s) = open(&repo);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "good": [ids[0].to_string()] }),
    );
    let before = git_state(&repo);
    let shown = status(&r, &mut s);
    // The good commit as bad: git refuses ("... was both good and bad").
    let e = err(
        &r,
        &mut s,
        "bisect.mark",
        json!({ "mark": "bad", "rev": ids[0].to_string() }),
    );
    assert!(
        matches!(
            e,
            EngineError::Git { .. } | EngineError::GitWithReason { .. }
        ),
        "{e}"
    );
    assert_eq!(git_state(&repo), before);
    assert_eq!(status(&r, &mut s), shown);
    assert!(!repo.path().join(".git/BISECT_HEAD").exists());
    // The bisect goes on.
    run(&r, &mut s, "bisect.mark", json!({ "mark": "good" }));
}

#[test]
fn an_assume_unchanged_file_the_step_would_overwrite_is_refused() {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    let (r, mut s) = open(&repo);
    run(
        &r,
        &mut s,
        "bisect.start",
        json!({ "good": [ids[0].to_string()] }),
    );
    repo.git(&["update-index", "--assume-unchanged", "f.txt"]);
    repo.write("f.txt", "hidden change\n");
    let before = git_state(&repo);
    let e = err(&r, &mut s, "bisect.mark", json!({ "mark": "good" }));
    assert!(matches!(e, EngineError::NotAllowed(_)), "{e}");
    assert_eq!(git_state(&repo), before);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("f.txt")).unwrap(),
        "hidden change\n"
    );
}
