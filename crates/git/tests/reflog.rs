//! Integration tests of `repo.reflog` (S71) with the `CliBackend` on temporary repos: the
//! entries of commands run from the terminal and by the app (commit, amend, checkout, reset,
//! rebase, branch creation) with their action, a branch's reflog, refs without a reflog
//! (tag, unborn HEAD, HEAD's reflog removed), unknown and invalid names, paging with
//! `skip`/`limit` checked against the reflog file (no gaps, no duplicates, `previous` and the
//! dates as git wrote them), `on_a_ref` of a commit dropped from the terminal and found again
//! with `branch.create`, an entry git leaves out (a value that is not a commit), messages with
//! unicode and newlines.

mod common;

use common::{Repo, START_TIME, TICK};
use project_domain::Oid;
use project_engine::{EngineError, Registry, Session};
use serde_json::{Value, json};
use std::sync::Arc;

fn open(repo: &Repo) -> (Registry, Session) {
    let r = Registry::builtin();
    let mut s = Session::new(Arc::new(Repo::opener()));
    r.run("repo.open", &mut s, json!({ "path": repo.path_str() }))
        .unwrap();
    (r, s)
}

fn run(r: &Registry, s: &mut Session, id: &str, params: Value) -> Value {
    r.run(id, s, params).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn reflog(repo: &Repo, params: Value) -> Value {
    let (r, mut s) = open(repo);
    run(&r, &mut s, "repo.reflog", params)
}

fn entries(page: &Value) -> Vec<Value> {
    page["entries"].as_array().unwrap().clone()
}

fn field(page: &Value, name: &str) -> Vec<String> {
    entries(page)
        .iter()
        .map(|e| e[name].as_str().unwrap().to_owned())
        .collect()
}

/// The lines of `.git/logs/<name>`, newest first: old id, new id, time, message.
fn log_file(repo: &Repo, name: &str) -> Vec<(String, String, i64, String)> {
    let text = std::fs::read_to_string(repo.path().join(".git/logs").join(name)).unwrap();
    let mut lines: Vec<_> = text
        .lines()
        .map(|line| {
            let (head, message) = line.split_once('\t').unwrap_or((line, ""));
            let parts: Vec<&str> = head.split(' ').collect();
            let time = parts[parts.len() - 2].parse().unwrap();
            (
                parts[0].to_owned(),
                parts[1].to_owned(),
                time,
                message.to_owned(),
            )
        })
        .collect();
    lines.reverse();
    lines
}

/// Three commits on `main` from the terminal.
fn three_commits() -> Repo {
    let repo = Repo::new();
    repo.commit_file("a.txt", "one\n", "one");
    repo.commit_file("a.txt", "two\n", "two");
    repo.commit_file("a.txt", "three\n", "three");
    repo
}

#[test]
fn terminal_commands_are_listed_with_their_action() {
    let repo = three_commits();
    repo.git(&["branch", "extra", "HEAD~2"]);
    repo.checkout("extra");
    repo.commit_file("e.txt", "e\n", "extra");
    repo.checkout("main");
    repo.git(&["commit", "--quiet", "--amend", "-m", "three, amended"]);
    repo.git(&["checkout", "--quiet", "-b", "side"]);
    repo.commit_file("s.txt", "s\n", "on side");
    repo.checkout("main");
    repo.git(&["reset", "--quiet", "--hard", "HEAD~1"]);
    repo.git(&["rebase", "--quiet", "side"]);
    repo.git(&["cherry-pick", "extra"]);
    repo.git(&["revert", "--no-edit", "HEAD"]);
    repo.git(&["merge", "--quiet", "--no-ff", "--no-edit", "extra"]);

    let page = reflog(&repo, json!({}));
    assert_eq!(page["ref"], "HEAD");
    assert_eq!(page["has_more"], false);
    let actions = field(&page, "action");
    let messages = field(&page, "message");
    let expected = [
        ("merge", "merge extra: "),
        ("revert", "revert: "),
        ("cherry-pick", "cherry-pick: extra"),
        ("rebase", "rebase (finish)"),
        ("rebase", "rebase (start)"),
        ("reset", "reset: moving to HEAD~1"),
        ("checkout", "checkout: moving from side to main"),
        ("commit", "commit: on side"),
        ("checkout", "checkout: moving from main to side"),
        ("amend", "commit (amend): three, amended"),
        ("checkout", "checkout: moving from extra to main"),
        ("commit", "commit: extra"),
        ("checkout", "checkout: moving from main to extra"),
        ("commit", "commit: three"),
        ("commit", "commit: two"),
        ("commit", "commit (initial): one"),
    ];
    // Git 2.30 writes the same messages; the rebase may add a `(pick)` entry.
    let shown: Vec<(&str, &str)> = actions
        .iter()
        .zip(&messages)
        .filter(|(_, m)| !m.starts_with("rebase (pick)"))
        .map(|(a, m)| (a.as_str(), m.as_str()))
        .collect();
    assert_eq!(shown.len(), expected.len(), "{messages:#?}");
    for ((action, message), (want_action, want_start)) in shown.iter().zip(expected) {
        assert_eq!(*action, want_action, "{message}");
        assert!(message.starts_with(want_start), "{message} / {want_start}");
    }
    let all = entries(&page);
    let last = all.last().unwrap();
    assert_eq!(last["subject"], "one");
    assert_eq!(last["previous"], Value::Null);
    assert_eq!(all[0]["selector"], "HEAD@{0}");
    assert_eq!(all[0]["id"], repo.rev("HEAD").to_string());
    assert_eq!(all[1]["id"], repo.rev("HEAD@{1}").to_string());
}

#[test]
fn the_apps_commands_are_listed_with_their_action() {
    let repo = three_commits();
    repo.write("a.txt", "staged\n");
    repo.stage(&["a.txt"]);
    let (r, mut s) = open(&repo);
    run(&r, &mut s, "commit.create", json!({ "message": "four" }));
    run(
        &r,
        &mut s,
        "commit.create",
        json!({ "message": "four, amended", "amend": true }),
    );
    run(&r, &mut s, "branch.create", json!({ "name": "topic" }));
    run(&r, &mut s, "branch.checkout", json!({ "name": "topic" }));
    let head = repo.rev("HEAD").to_string();
    run(
        &r,
        &mut s,
        "rebase.start",
        json!({ "base": "HEAD~1", "steps": [
            { "action": "reword", "commit": head, "message": "four, reworded" }
        ] }),
    );
    run(
        &r,
        &mut s,
        "branch.reset",
        json!({ "target": "HEAD~1", "mode": "hard" }),
    );
    run(&r, &mut s, "edit.undo", json!({}));
    run(&r, &mut s, "commit.checkout", json!({ "rev": "HEAD~2" }));

    let page = run(&r, &mut s, "repo.reflog", json!({}));
    let mut actions = field(&page, "action");
    actions.dedup();
    assert_eq!(
        actions,
        [
            "checkout", "undo", "reset", "rebase", "checkout", "amend", "commit"
        ],
        "{:#?}",
        field(&page, "message")
    );
    // The branch's own reflog: created by the app, then rebased, reset and put back.
    let topic = run(&r, &mut s, "repo.reflog", json!({ "ref": "topic" }));
    assert_eq!(topic["ref"], "refs/heads/topic");
    let mut actions = field(&topic, "action");
    actions.dedup();
    assert_eq!(actions, ["undo", "reset", "rebase", "branch"]);
    assert_eq!(entries(&topic)[0]["selector"], "refs/heads/topic@{0}");
    // The amended commit: in the reflog, held only by its backup.
    let amended = entries(&page)
        .into_iter()
        .find(|e| e["message"] == "commit: four")
        .unwrap();
    assert_eq!(amended["on_a_ref"], false);
}

#[test]
fn refs_without_a_reflog_are_empty_and_unknown_names_are_errors() {
    let repo = Repo::new();
    // Unborn HEAD.
    let page = reflog(&repo, json!({}));
    assert_eq!(
        page,
        json!({ "ref": "HEAD", "entries": [], "has_more": false })
    );
    repo.commit_file("a.txt", "a\n", "one");
    repo.tag("v1", "HEAD");
    let tag = reflog(&repo, json!({ "ref": "v1" }));
    assert_eq!(tag["ref"], "refs/tags/v1");
    assert_eq!(tag["entries"], json!([]));
    // A branch wins over a tag with the same name; the full name reaches the tag.
    repo.tag("main", "HEAD");
    assert_eq!(
        reflog(&repo, json!({ "ref": "main" }))["ref"],
        "refs/heads/main"
    );
    assert_eq!(
        reflog(&repo, json!({ "ref": "refs/tags/main" }))["entries"],
        json!([])
    );
    // Without HEAD's reflog git would show the branch's under HEAD's name: empty instead.
    std::fs::remove_file(repo.path().join(".git/logs/HEAD")).unwrap();
    assert_eq!(reflog(&repo, json!({}))["entries"], json!([]));
    assert_eq!(entries(&reflog(&repo, json!({ "ref": "main" }))).len(), 1);

    let (r, mut s) = open(&repo);
    for name in ["nope", "refs/heads/nope", "refs/heads"] {
        let err = r
            .run("repo.reflog", &mut s, json!({ "ref": name }))
            .unwrap_err();
        assert!(
            matches!(&err, EngineError::UnknownRev(n) if n == name),
            "{name}: {err:?}"
        );
    }
    for name in ["HEAD~1", "main@{1}", "-p", "--output=x", "a..b", "main^"] {
        let err = r
            .run("repo.reflog", &mut s, json!({ "ref": name }))
            .unwrap_err();
        assert!(
            matches!(
                &err,
                EngineError::InvalidParams {
                    id: "repo.reflog",
                    ..
                }
            ),
            "{name}: {err:?}"
        );
    }
}

#[test]
fn pages_follow_the_reflog_file() {
    let repo = three_commits();
    repo.branch("other");
    for _ in 0..6 {
        repo.checkout("other");
        repo.checkout("main");
    }
    let file = log_file(&repo, "HEAD");
    assert_eq!(file.len(), 15);
    let all = entries(&reflog(&repo, json!({})));
    assert_eq!(all.len(), file.len());
    for (i, (entry, (old, new, time, message))) in all.iter().zip(&file).enumerate() {
        assert_eq!(entry["index"], i);
        assert_eq!(entry["selector"], format!("HEAD@{{{i}}}"));
        assert_eq!(entry["id"], *new);
        assert_eq!(entry["date"], *time, "the entry's time, not the commit's");
        assert_eq!(entry["message"], *message);
        let previous = entry["previous"].as_str().map(str::to_owned);
        let zero = old.bytes().all(|b| b == b'0');
        assert_eq!(previous, (!zero).then(|| old.clone()), "{i}");
    }
    // The dates are those of the test clock (the committer date of each command).
    let newest = all[0]["date"].as_i64().unwrap();
    assert!(newest > START_TIME && (newest - START_TIME) % TICK == 0);

    for limit in [1, 4, 5, 14, 15, 16] {
        let mut paged = Vec::new();
        let mut skip = 0;
        loop {
            let page = reflog(&repo, json!({ "skip": skip, "limit": limit }));
            let got = entries(&page);
            skip += got.len();
            paged.extend(got);
            if !page["has_more"].as_bool().unwrap() {
                break;
            }
        }
        assert_eq!(paged, all, "limit {limit}");
    }
    let past = reflog(&repo, json!({ "skip": 40 }));
    assert_eq!(past["entries"], json!([]));
    assert_eq!(past["has_more"], false);
    let one = reflog(&repo, json!({ "skip": 14, "limit": 1 }));
    assert_eq!(one["has_more"], false);
    assert_eq!(entries(&one)[0]["previous"], Value::Null);
}

#[test]
fn a_commit_dropped_from_the_terminal_is_on_no_ref_until_a_branch_holds_it() {
    let repo = three_commits();
    let dropped = repo.rev("HEAD");
    repo.git(&["reset", "--quiet", "--hard", "HEAD~1"]);
    let (r, mut s) = open(&repo);
    let page = run(&r, &mut s, "repo.reflog", json!({}));
    let all = entries(&page);
    assert_eq!(all[0]["action"], "reset");
    assert_eq!(all[0]["on_a_ref"], true);
    assert_eq!(all[0]["previous"], dropped.to_string());
    assert_eq!(all[1]["id"], dropped.to_string());
    assert_eq!(all[1]["on_a_ref"], false);
    // Not on the branch's reflog view either, until a branch is created at it.
    run(
        &r,
        &mut s,
        "branch.create",
        json!({ "name": "found", "start": dropped.to_string() }),
    );
    let page = run(&r, &mut s, "repo.reflog", json!({}));
    assert_eq!(entries(&page)[1]["on_a_ref"], true);
    let found = run(&r, &mut s, "repo.reflog", json!({ "ref": "found" }));
    assert_eq!(entries(&found)[0]["action"], "branch");
    assert_eq!(entries(&found)[0]["id"], dropped.to_string());
    // A tag or a remote branch holds it too; a stash only does not.
    run(
        &r,
        &mut s,
        "branch.delete",
        json!({ "name": "found", "confirm": true }),
    );
    let page = run(&r, &mut s, "repo.reflog", json!({}));
    assert_eq!(entries(&page)[1]["on_a_ref"], false, "{page:#}");
    repo.tag("keep", &dropped.to_string());
    let page = run(&r, &mut s, "repo.reflog", json!({}));
    assert_eq!(entries(&page)[1]["on_a_ref"], true);
}

#[test]
fn an_entry_whose_value_is_not_a_commit_is_left_out_and_breaks_previous() {
    let repo = three_commits();
    let always = ["-c", "core.logAllRefUpdates=always"];
    repo.git(
        &[
            &always[..],
            &["tag", "-a", "-m", "annotated", "t", "HEAD~2"],
        ]
        .concat(),
    );
    repo.git(&[&always[..], &["tag", "-f", "t", "HEAD~1"]].concat());
    repo.git(&[&always[..], &["tag", "-f", "t", "HEAD"]].concat());
    let page = reflog(&repo, json!({ "ref": "t" }));
    assert_eq!(page["ref"], "refs/tags/t");
    let all = entries(&page);
    // Entry 2 (the tag object) is not listed: 1 has no known previous.
    assert_eq!(all.len(), 2, "{page:#}");
    assert_eq!(all[0]["index"], 0);
    assert_eq!(all[0]["previous"], repo.rev("HEAD~1").to_string());
    assert_eq!(all[1]["index"], 1);
    assert_eq!(all[1]["previous"], Value::Null);
}

#[test]
fn unicode_and_newlines_in_messages() {
    let repo = Repo::new();
    repo.write("a.txt", "a\n");
    repo.stage(&["a.txt"]);
    repo.git(&[
        "commit",
        "--quiet",
        "-m",
        "Ünïcødé ✓ first line\nsecond line\n\nbody",
    ]);
    let head = repo.rev("HEAD").to_string();
    repo.commit_file("b.txt", "b\n", "second");
    repo.git(&[
        "update-ref",
        "-m",
        "script: «moved»\nwith a newline",
        "refs/heads/main",
        &head,
    ]);
    repo.git(&["branch", "ünï/branch"]);
    let page = reflog(&repo, json!({ "ref": "main" }));
    let all = entries(&page);
    assert_eq!(all.len(), 3);
    assert_eq!(all[0]["action"], "other");
    assert_eq!(all[0]["message"], log_file(&repo, "refs/heads/main")[0].3);
    assert!(
        all[0]["message"]
            .as_str()
            .unwrap()
            .starts_with("script: «moved»")
    );
    assert_eq!(all[0]["subject"], "Ünïcødé ✓ first line second line");
    // Git puts only the first line of the message in the reflog.
    assert_eq!(all[2]["message"], "commit (initial): Ünïcødé ✓ first line");
    let branch = reflog(&repo, json!({ "ref": "ünï/branch" }));
    assert_eq!(branch["ref"], "refs/heads/ünï/branch");
    assert_eq!(entries(&branch)[0]["selector"], "refs/heads/ünï/branch@{0}");
    assert_eq!(entries(&branch)[0]["action"], "branch");
}

#[test]
fn stash_and_remote_branches() {
    let remote = Repo::bare();
    let repo = three_commits();
    repo.add_remote("origin", &remote);
    repo.push("origin", "main", "main");
    repo.git(&["fetch", "--quiet", "origin"]);
    repo.write("a.txt", "changed\n");
    repo.stash();
    let stash = reflog(&repo, json!({ "ref": "stash" }));
    assert_eq!(stash["ref"], "refs/stash");
    assert_eq!(entries(&stash)[0]["action"], "stash");
    let origin = reflog(&repo, json!({ "ref": "origin/main" }));
    assert_eq!(origin["ref"], "refs/remotes/origin/main");
    assert_eq!(entries(&origin)[0]["id"], repo.rev("main").to_string());
    let _: Oid = repo.rev("origin/main");
}
