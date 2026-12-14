//! Tests of `repo.reflog` on the `MemoryBackend` (with real git: `crates/git/tests/reflog.rs`).
//!
//! The sample: `main` at `c12` (parent `c11`), `feature/graph` at `c9`, `origin/main` at `c11`,
//! tag `v0.1.0`; README.md and docs/guide.md staged. It is built in code: no reflog yet.

use crate::test_util::oid;
use crate::{EngineError, MemoryBackend, MemoryOpener, Registry, Session};
use serde_json::{Value, json};
use std::sync::Arc;

fn opened_with(repo: MemoryBackend) -> (Registry, Session) {
    let mut opener = MemoryOpener::default();
    opener.insert("r", repo);
    let mut s = Session::new(Arc::new(opener));
    let r = Registry::builtin();
    r.run("repo.open", &mut s, json!({ "path": "r" })).unwrap();
    (r, s)
}

fn run(r: &Registry, s: &mut Session, id: &str, params: Value) -> Value {
    r.run(id, s, params).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn reflog(r: &Registry, s: &mut Session, params: Value) -> Value {
    run(r, s, "repo.reflog", params)
}

/// `(action, message)` of every entry.
fn actions(page: &Value) -> Vec<(String, String)> {
    page["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["action"].as_str().unwrap().to_owned(),
                e["message"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn head_id(r: &Registry, s: &mut Session) -> String {
    run(r, s, "commit.show", json!({ "id": "HEAD" }))["commit"]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_repo_built_in_code_has_empty_reflogs_and_unknown_refs_are_errors() {
    let (r, mut s) = opened_with(MemoryBackend::sample());
    let page = reflog(&r, &mut s, json!({}));
    assert_eq!(
        page,
        json!({ "ref": "HEAD", "entries": [], "has_more": false })
    );
    // A tag has no reflog.
    let tag = reflog(&r, &mut s, json!({ "ref": "v0.1.0" }));
    assert_eq!(tag["ref"], "refs/tags/v0.1.0");
    assert_eq!(tag["entries"], json!([]));
    let err = r
        .run("repo.reflog", &mut s, json!({ "ref": "nope" }))
        .unwrap_err();
    assert!(
        matches!(err, EngineError::UnknownRev(ref n) if n == "nope"),
        "{err:?}"
    );
    for bad in ["HEAD~1", "main@{1}", "-p", "--all", "a..b", ""] {
        let err = r
            .run("repo.reflog", &mut s, json!({ "ref": bad }))
            .unwrap_err();
        assert!(
            matches!(&err, EngineError::InvalidParams { id: "repo.reflog", reason } if reason.key() == "engine-reflog-name"),
            "{bad}: {err:?}"
        );
    }
    assert!(r.run("repo.reflog", &mut s, json!({ "extra": 1 })).is_err());
}

#[test]
fn commit_amend_checkout_reset_and_undo_are_recorded() {
    let (r, mut s) = opened_with(MemoryBackend::sample());
    run(
        &r,
        &mut s,
        "commit.create",
        json!({ "message": "Add docs" }),
    );
    let first = head_id(&r, &mut s);
    run(
        &r,
        &mut s,
        "commit.create",
        json!({ "message": "Add docs, fixed", "amend": true }),
    );
    let amended = head_id(&r, &mut s);
    run(&r, &mut s, "branch.create", json!({ "name": "topic" }));
    // Worktree changes stay: a checkout to the same commit.
    run(&r, &mut s, "branch.checkout", json!({ "name": "topic" }));
    run(&r, &mut s, "branch.checkout", json!({ "name": "main" }));
    run(
        &r,
        &mut s,
        "branch.reset",
        json!({ "target": oid(11).to_string(), "mode": "soft" }),
    );
    run(&r, &mut s, "edit.undo", json!({}));

    let page = reflog(&r, &mut s, json!({}));
    let got: Vec<String> = actions(&page).into_iter().map(|(a, _)| a).collect();
    assert_eq!(
        got,
        ["undo", "reset", "checkout", "checkout", "amend", "commit"]
    );
    let entries = page["entries"].as_array().unwrap();
    assert_eq!(entries[5]["message"], "commit: Add docs");
    assert_eq!(entries[5]["id"], first);
    assert_eq!(entries[5]["previous"], Value::Null);
    assert_eq!(entries[5]["selector"], "HEAD@{5}");
    assert_eq!(entries[4]["message"], "commit (amend): Add docs, fixed");
    assert_eq!(entries[4]["previous"], first);
    assert_eq!(entries[4]["subject"], "Add docs, fixed");
    assert_eq!(entries[3]["message"], "checkout: moving from main to topic");
    assert_eq!(entries[2]["message"], "checkout: moving from topic to main");
    assert_eq!(entries[1]["id"], oid(11).to_string());
    assert_eq!(entries[1]["previous"], amended);
    assert_eq!(entries[0]["id"], amended);
    assert_eq!(entries[0]["index"], 0);
    // The commit rewritten by amend is on no ref (only in its backup), the others are.
    assert_eq!(entries[5]["on_a_ref"], false);
    assert_eq!(entries[4]["on_a_ref"], true);
    // Newest first, dates never going back.
    let dates: Vec<i64> = entries
        .iter()
        .map(|e| e["date"].as_i64().unwrap())
        .collect();
    assert!(dates.windows(2).all(|w| w[0] >= w[1]), "{dates:?}");

    // The branch has its own reflog, and `topic` the one of its creation.
    let main = reflog(&r, &mut s, json!({ "ref": "main" }));
    assert_eq!(main["ref"], "refs/heads/main");
    let got: Vec<String> = actions(&main).into_iter().map(|(a, _)| a).collect();
    assert_eq!(got, ["undo", "reset", "amend", "commit"]);
    assert_eq!(main["entries"][0]["selector"], "refs/heads/main@{0}");
    let topic = reflog(&r, &mut s, json!({ "ref": "refs/heads/topic" }));
    assert_eq!(
        actions(&topic),
        [(
            "branch".to_owned(),
            format!("project: branch.create topic at {amended}")
        )]
    );
}

#[test]
fn paging_has_no_gaps_nor_duplicates() {
    let (r, mut s) = opened_with(MemoryBackend::sample());
    // A clean worktree, so every checkout can go anywhere.
    run(
        &r,
        &mut s,
        "stash.push",
        json!({ "include_untracked": true }),
    );
    for n in 0..7 {
        let name = if n % 2 == 0 { "feature/graph" } else { "main" };
        run(
            &r,
            &mut s,
            "commit.checkout",
            json!({ "rev": oid(9 + n % 3).to_string() }),
        );
        run(&r, &mut s, "branch.checkout", json!({ "name": name }));
    }
    let all = reflog(&r, &mut s, json!({ "limit": 1000 }));
    let all = all["entries"].as_array().unwrap().clone();
    assert_eq!(all.len(), 14);
    let mut paged = Vec::new();
    let mut skip = 0;
    loop {
        let page = reflog(&r, &mut s, json!({ "skip": skip, "limit": 4 }));
        let entries = page["entries"].as_array().unwrap();
        paged.extend(entries.iter().cloned());
        skip += entries.len();
        if !page["has_more"].as_bool().unwrap() {
            break;
        }
    }
    assert_eq!(paged, all);
    let last = reflog(&r, &mut s, json!({ "skip": 12, "limit": 2 }));
    assert_eq!(last["has_more"], false);
    assert_eq!(last["entries"][1]["previous"], Value::Null);
    let past = reflog(&r, &mut s, json!({ "skip": 20 }));
    assert_eq!(past["entries"], json!([]));
    assert_eq!(past["has_more"], false);
    let none = reflog(&r, &mut s, json!({ "limit": 0 }));
    assert_eq!(none["entries"], json!([]));
    assert_eq!(none["has_more"], true);
}

#[test]
fn a_commit_dropped_outside_is_off_the_refs_until_a_branch_holds_it() {
    let mut repo = MemoryBackend::sample();
    // `git reset --hard c11` from the terminal: c12 is held by no ref any more.
    repo.move_branch_outside("main", oid(11), "reset: moving to HEAD~1");
    let (r, mut s) = opened_with(repo);
    let page = reflog(&r, &mut s, json!({}));
    assert_eq!(
        actions(&page),
        [("reset".to_owned(), "reset: moving to HEAD~1".to_owned())]
    );
    // Nothing older: `c12` is not in the reflog; the branch is listed with it.
    let main = reflog(&r, &mut s, json!({ "ref": "main" }));
    assert_eq!(main["entries"][0]["id"], oid(11).to_string());
    assert_eq!(main["entries"][0]["on_a_ref"], true);

    // Back to c12 from the terminal too, then away again: c12 is in the reflog, on no ref.
    let mut repo = MemoryBackend::sample();
    repo.move_branch_outside("main", oid(11), "reset: moving to HEAD~1");
    repo.move_branch_outside("main", oid(12), "reset: moving to c12");
    repo.move_branch_outside("main", oid(11), "reset: moving to HEAD~1");
    let (r, mut s) = opened_with(repo);
    let page = reflog(&r, &mut s, json!({}));
    let lost = &page["entries"][1];
    assert_eq!(lost["id"], oid(12).to_string());
    assert_eq!(lost["on_a_ref"], false);
    assert_eq!(lost["selector"], "HEAD@{1}");
    run(
        &r,
        &mut s,
        "branch.create",
        json!({ "name": "found", "start": lost["id"] }),
    );
    let page = reflog(&r, &mut s, json!({}));
    assert_eq!(page["entries"][1]["on_a_ref"], true);
}

#[test]
fn rename_keeps_the_reflog_and_delete_removes_it() {
    let (r, mut s) = opened_with(MemoryBackend::sample());
    run(&r, &mut s, "branch.create", json!({ "name": "a" }));
    run(
        &r,
        &mut s,
        "branch.rename",
        json!({ "name": "a", "new_name": "b" }),
    );
    let b = reflog(&r, &mut s, json!({ "ref": "b" }));
    let got: Vec<String> = actions(&b).into_iter().map(|(a, _)| a).collect();
    assert_eq!(got, ["branch", "branch"]);
    assert_eq!(
        b["entries"][0]["message"],
        "Branch: renamed refs/heads/a to refs/heads/b"
    );
    let err = r
        .run("repo.reflog", &mut s, json!({ "ref": "a" }))
        .unwrap_err();
    assert!(matches!(err, EngineError::UnknownRev(_)), "{err:?}");
    run(
        &r,
        &mut s,
        "branch.delete",
        json!({ "name": "b", "confirm": true }),
    );
    // Created again: a new reflog, without the entries of the deleted branch.
    run(&r, &mut s, "branch.create", json!({ "name": "b" }));
    let b = reflog(&r, &mut s, json!({ "ref": "b" }));
    assert_eq!(b["entries"].as_array().unwrap().len(), 1);
}

#[test]
fn stash_and_remote_branches() {
    let (r, mut s) = opened_with(MemoryBackend::sample());
    run(&r, &mut s, "stash.push", json!({ "message": "wip" }));
    let stash = reflog(&r, &mut s, json!({ "ref": "stash" }));
    assert_eq!(stash["ref"], "refs/stash");
    assert_eq!(stash["entries"][0]["action"], "stash");
    assert_eq!(stash["entries"][0]["selector"], "refs/stash@{0}");
    run(&r, &mut s, "remote.fetch", json!({ "remote": "origin" }));
    let remote = reflog(&r, &mut s, json!({ "ref": "origin/feature/graph" }));
    assert_eq!(remote["ref"], "refs/remotes/origin/feature/graph");
    assert_eq!(remote["entries"][0]["action"], "fetch");
    assert_eq!(remote["entries"][0]["id"], oid(13).to_string());
}
