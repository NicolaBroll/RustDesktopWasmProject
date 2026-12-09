//! Integration tests of `backup.list` and `backup.delete` (S68) and of `stash.apply {"rev"}`
//! with the `CliBackend` on temporary repos: every kind of backup the app writes, produced by
//! running the real commands, recognised by name; held elsewhere (branch, tag, remote branch)
//! or only by a stash; delete by name and by age, with `confirm`, in one transaction; names
//! outside the namespace, a ref moved since the list, a symbolic ref and journal-named
//! backups refused; a stash-like backup applied by id. Also (safety review): the backup of a
//! rebase or squash merge stopped on a conflict (`in_operation`) never deleted, the set
//! confirmed by age checked against `expected`, a non-UTF-8 name skipped, the tag object of an
//! annotated tag counted as lost.

mod common;

use common::Repo;
use project_domain::Oid;
use project_engine::{EngineError, GitRefs, Registry, Session};
use serde_json::{Value, json};
use std::collections::BTreeSet;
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

fn list(r: &Registry, s: &mut Session) -> Vec<Value> {
    run(r, s, "backup.list", json!({}))["backups"]
        .as_array()
        .unwrap()
        .clone()
}

/// The backup refs as git sees them.
fn backup_refs(repo: &Repo) -> String {
    repo.git(&[
        "for-each-ref",
        "--format=%(refname) %(objectname)",
        "refs/project/backup/",
    ])
}

fn of_kind(list: &[Value], kind: &str) -> Value {
    list.iter()
        .find(|b| b["kind"] == kind)
        .unwrap_or_else(|| panic!("no {kind} in {list:#?}"))
        .clone()
}

/// The `expected` list of a `ConfirmRequired` of `backup.delete` by age.
fn confirm_expected(result: &Result<Value, EngineError>) -> Value {
    match result {
        Err(EngineError::ConfirmRequired {
            expected: Some(e), ..
        }) => serde_json::from_str(e).unwrap(),
        other => panic!("unexpected {other:?}"),
    }
}

/// The entry of `name` in the list.
fn named(list: &[Value], name: &str) -> Value {
    list.iter()
        .find(|b| b["ref"] == name)
        .unwrap_or_else(|| panic!("no {name} in {list:#?}"))
        .clone()
}

/// The names in `deleted` or `kept`.
fn names(list: &Value) -> BTreeSet<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|b| b["ref"].as_str().unwrap().to_owned())
        .collect()
}

fn key(result: Result<Value, EngineError>) -> String {
    match result {
        Err(EngineError::NotAllowed(m)) => m.key().to_owned(),
        Err(EngineError::InvalidParams { reason, .. }) => reason.key().to_owned(),
        Err(EngineError::ConfirmRequired { reason, .. }) => reason.key().to_owned(),
        other => panic!("unexpected {other:?}"),
    }
}

/// `repo` with `origin` (a bare repo) and a second clone `other` that writes to it.
struct Remote {
    repo: Repo,
    origin: Repo,
    other: Repo,
}

fn with_remote() -> Remote {
    let origin = Repo::bare();
    let repo = Repo::new();
    repo.add_remote("origin", &origin);
    repo.commit_file("a.txt", "1\n2\n3\n", "first");
    repo.push("origin", "HEAD", "main");
    repo.set_upstream("main", "origin");
    let other = Repo::new();
    other.add_remote("origin", &origin);
    other.git(&["fetch", "--quiet", "origin"]);
    other.git(&["reset", "--quiet", "--hard", "origin/main"]);
    Remote {
        repo,
        origin,
        other,
    }
}

/// A merge stopped on a conflict on `c.txt` (branch `theirs`), then left to the caller.
fn merge_conflict(r: &Registry, s: &mut Session, repo: &Repo, branch: &str) {
    repo.diverge(branch, "c.txt", "ours\n", "theirs\n");
    let out = run(r, s, "merge.start", json!({ "rev": branch }));
    assert_eq!(out["in_progress"], true, "{out}");
}

#[test]
fn every_kind_the_app_writes_is_listed_by_name() {
    let Remote {
        repo,
        origin: _origin,
        other,
    } = with_remote();
    let (r, mut s) = open(&repo);

    // index: a staged version neither in HEAD nor in the worktree.
    repo.write("a.txt", "1\n2\n3\nstaged\n");
    repo.stage(&["a.txt"]);
    repo.write("a.txt", "1\n2\n3\nworktree\n");
    run(&r, &mut s, "index.stage", json!({ "paths": ["a.txt"] }));
    run(&r, &mut s, "commit.create", json!({ "message": "second" }));
    // undo of an amend: the amended commit is saved; redo after the amend backup is gone
    // saves the original.
    run(
        &r,
        &mut s,
        "commit.create",
        json!({ "message": "second, amended", "amend": true }),
    );
    let amend = list(&r, &mut s);
    let amend = of_kind(&amend, "amend");
    run(&r, &mut s, "edit.undo", json!({}));
    repo.git(&["update-ref", "-d", amend["ref"].as_str().unwrap()]);
    run(&r, &mut s, "edit.redo", json!({}));
    // amend (again, the first one was removed by hand).
    run(
        &r,
        &mut s,
        "commit.create",
        json!({ "message": "second, amended twice", "amend": true }),
    );
    // discard, clean, ignore.
    repo.write("a.txt", "changed\n");
    run(
        &r,
        &mut s,
        "worktree.discard",
        json!({ "paths": ["a.txt"], "confirm": true }),
    );
    repo.write("u.txt", "untracked\n");
    run(
        &r,
        &mut s,
        "worktree.clean",
        json!({ "paths": ["u.txt"], "confirm": true }),
    );
    repo.write(".gitignore", "x\n");
    run(
        &r,
        &mut s,
        "worktree.ignore",
        json!({ "patterns": ["*.log"] }),
    );
    repo.stage(&[".gitignore"]);
    run(&r, &mut s, "commit.create", json!({ "message": "ignore" }));
    // stash (drop).
    repo.write("a.txt", "stashed\n");
    let pushed = run(&r, &mut s, "stash.push", json!({}));
    run(
        &r,
        &mut s,
        "stash.drop",
        json!({ "index": 0, "expected": pushed["stash"]["id"], "confirm": true }),
    );
    // reset (hard with local changes).
    repo.write("a.txt", "lost by a reset\n");
    let head = repo.rev("HEAD").to_string();
    run(
        &r,
        &mut s,
        "branch.reset",
        json!({ "target": "HEAD", "mode": "hard", "confirm": true, "expected": head }),
    );
    // tag-delete, delete (a branch with its own commit).
    run(&r, &mut s, "tag.create", json!({ "name": "v1" }));
    run(
        &r,
        &mut s,
        "tag.delete",
        json!({ "name": "v1", "confirm": true }),
    );
    repo.branch("side");
    repo.checkout("side");
    repo.commit_file("side.txt", "side\n", "side");
    repo.checkout("main");
    run(
        &r,
        &mut s,
        "branch.delete",
        json!({ "name": "side", "confirm": true }),
    );
    // detached: a commit on a detached HEAD left behind.
    run(&r, &mut s, "commit.checkout", json!({ "rev": "HEAD" }));
    repo.commit_file("d.txt", "detached\n", "detached");
    run(&r, &mut s, "branch.checkout", json!({ "name": "main" }));
    // merge, cherry-pick, revert.
    repo.branch("m1");
    repo.checkout("m1");
    repo.commit_file("m.txt", "m\n", "m1");
    repo.checkout("main");
    run(
        &r,
        &mut s,
        "merge.start",
        json!({ "rev": "m1", "no_ff": true }),
    );
    repo.checkout("m1");
    let pick = repo.commit_file("p.txt", "p\n", "to pick");
    repo.checkout("main");
    run(
        &r,
        &mut s,
        "commit.cherry_pick",
        json!({ "rev": pick.to_string() }),
    );
    run(&r, &mut s, "commit.revert", json!({ "rev": "HEAD" }));
    // merge-abort, conflict (resolution of a file), cherry-pick-abort, revert-abort.
    merge_conflict(&r, &mut s, &repo, "t1");
    let shown = run(&r, &mut s, "conflict.show", json!({ "path": "c.txt" }));
    run(
        &r,
        &mut s,
        "conflict.resolve",
        json!({ "path": "c.txt", "digest": shown["digest"], "content": "both\n" }),
    );
    run(&r, &mut s, "merge.abort", json!({ "confirm": true }));
    let theirs = repo.rev("t1").to_string();
    let out = run(&r, &mut s, "commit.cherry_pick", json!({ "rev": theirs }));
    assert_eq!(out["in_progress"], true, "{out}");
    run(&r, &mut s, "cherry_pick.abort", json!({ "confirm": true }));
    // Revert of the commit that wrote `ours`, after another change of the same line.
    let ours = repo.rev("HEAD");
    repo.commit_file("c.txt", "ours again\n", "change c");
    let out = run(
        &r,
        &mut s,
        "commit.revert",
        json!({ "rev": ours.to_string() }),
    );
    assert_eq!(out["in_progress"], true, "{out}");
    run(&r, &mut s, "revert.abort", json!({ "confirm": true }));
    // rebase (reword of HEAD), rebase-abort (a step that conflicts).
    let head = repo.rev("HEAD").to_string();
    run(
        &r,
        &mut s,
        "rebase.start",
        json!({ "base": "HEAD~1", "steps": [{ "action": "reword", "commit": head, "message": "reworded" }] }),
    );
    let top = repo.rev("HEAD").to_string();
    let below = repo.rev("HEAD~1").to_string();
    let out = run(
        &r,
        &mut s,
        "rebase.start",
        json!({ "base": "HEAD~2", "steps": [
            { "action": "pick", "commit": top },
            { "action": "pick", "commit": below },
        ] }),
    );
    assert_eq!(out["in_progress"], true, "{out}");
    run(&r, &mut s, "rebase.abort", json!({ "confirm": true }));
    // push (force), pull, push-delete, prune, remote.
    run(&r, &mut s, "remote.push", json!({}));
    other.git(&["fetch", "--quiet", "origin"]);
    other.git(&["reset", "--quiet", "--hard", "origin/main"]);
    other.commit_file("o.txt", "other\n", "from other");
    other.git(&["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
    run(&r, &mut s, "remote.pull", json!({}));
    repo.git(&["reset", "--quiet", "--hard", "HEAD~1"]);
    repo.commit_file("f.txt", "force\n", "diverged");
    let seen = repo.rev("origin/main").to_string();
    run(
        &r,
        &mut s,
        "remote.push",
        json!({ "force": true, "confirm": true, "expected": seen }),
    );
    other.git(&["checkout", "--quiet", "-b", "gone"]);
    other.commit_file("g.txt", "gone\n", "gone");
    other.git(&["push", "--quiet", "origin", "gone"]);
    other.git(&["checkout", "--quiet", "-b", "pruned"]);
    other.commit_file("q.txt", "pruned\n", "pruned");
    other.git(&["push", "--quiet", "origin", "pruned"]);
    run(&r, &mut s, "remote.fetch", json!({}));
    let gone = repo.rev("origin/gone").to_string();
    run(
        &r,
        &mut s,
        "remote.delete_branch",
        json!({ "remote": "origin", "branch": "gone", "confirm": true, "expected": gone }),
    );
    other.git(&["push", "--quiet", "origin", "--delete", "pruned"]);
    run(&r, &mut s, "remote.fetch", json!({ "prune": true }));
    other.git(&["checkout", "--quiet", "-b", "forked"]);
    other.commit_file("k.txt", "fork\n", "fork only");
    other.git(&["push", "--quiet", "origin", "forked"]);
    let origin_path = repo.git(&["remote", "get-url", "origin"]);
    run(
        &r,
        &mut s,
        "remote.add",
        json!({ "name": "fork", "url": origin_path, "fetch": true }),
    );
    run(
        &r,
        &mut s,
        "remote.remove",
        json!({ "name": "fork", "confirm": true }),
    );
    // worktree: a detached worktree with a commit of its own, removed.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wt");
    let path = path.to_str().unwrap();
    run(
        &r,
        &mut s,
        "worktree.add",
        json!({ "path": path, "start": "HEAD" }),
    );
    let out = std::process::Command::new("git")
        .args([
            "-C",
            path,
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "in worktree",
        ])
        .envs(common::GIT_ENV.iter().copied())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    run(
        &r,
        &mut s,
        "worktree.remove",
        json!({ "path": path, "confirm": true }),
    );

    let listed = list(&r, &mut s);
    let kinds: BTreeSet<&str> = listed.iter().map(|b| b["kind"].as_str().unwrap()).collect();
    let expected: BTreeSet<&str> = [
        "amend",
        "undo",
        "redo",
        "index",
        "discard",
        "clean",
        "ignore",
        "reset",
        "stash",
        "pull",
        "push",
        "push-delete",
        "prune",
        "merge",
        "merge-abort",
        "cherry-pick",
        "cherry-pick-abort",
        "revert",
        "revert-abort",
        "rebase",
        "rebase-abort",
        "conflict",
        "detached",
        "delete",
        "tag-delete",
        "remote",
        "worktree",
    ]
    .into_iter()
    .collect();
    assert_eq!(kinds, expected, "{listed:#?}");
    // Every ref of git is there, once, newest first, with the time of the name.
    assert_eq!(listed.len(), backup_refs(&repo).lines().count());
    let created: Vec<i64> = listed
        .iter()
        .map(|b| b["created"].as_i64().unwrap())
        .collect();
    assert!(created.windows(2).all(|w| w[0] >= w[1]), "{created:?}");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    for b in &listed {
        let name = b["ref"].as_str().unwrap();
        assert_eq!(repo.rev(name).to_string(), b["id"], "{name}");
        assert!((now - b["created"].as_i64().unwrap()).abs() < 3600, "{b}");
    }
    // The stash-like ones: the stash, the discard and the reset (no raw bytes here).
    for kind in ["stash", "discard", "reset"] {
        assert_eq!(of_kind(&listed, kind)["stash_like"], true, "{kind}");
    }
    for kind in ["amend", "index", "merge", "worktree", "clean"] {
        assert_eq!(of_kind(&listed, kind)["stash_like"], false, "{kind}");
    }
    // The undo/redo journal still names the amend, discard...: in_journal.
    assert_eq!(of_kind(&listed, "discard")["in_journal"], true);
    assert_eq!(of_kind(&listed, "index")["in_journal"], false);
    // The tag object of a deleted annotated tag would be listed too; here a lightweight one:
    // a commit already on main.
    assert_eq!(of_kind(&listed, "tag-delete")["held_elsewhere"], true);
    assert_eq!(of_kind(&listed, "detached")["held_elsewhere"], false);
}

#[test]
fn held_elsewhere_counts_branches_tags_and_remote_branches_not_a_stash() {
    let repo = Repo::new();
    repo.commit_file("a.txt", "1\n", "first");
    let (r, mut s) = open(&repo);
    let c2 = repo.commit_file("a.txt", "2\n", "second");
    // A stash based on c2, then c2 amended: c2 is held only by the stash (and the backup).
    repo.write("a.txt", "3\n");
    run(&r, &mut s, "stash.push", json!({}));
    run(
        &r,
        &mut s,
        "commit.create",
        json!({ "message": "second, amended", "amend": true }),
    );
    let amend = of_kind(&list(&r, &mut s), "amend");
    assert_eq!(amend["id"], c2.to_string());
    assert_eq!(amend["held_elsewhere"], false, "a stash does not count");
    assert_eq!(amend["subject"], "second");
    assert_eq!(amend["in_journal"], true);

    for (make, remove) in [
        (
            vec!["update-ref", "refs/remotes/origin/x"],
            vec!["update-ref", "-d", "refs/remotes/origin/x"],
        ),
        (vec!["tag", "keep"], vec!["tag", "-d", "keep"]),
        (vec!["branch", "keep"], vec!["branch", "-D", "keep"]),
    ] {
        let c2 = c2.to_string();
        repo.git(&[&make[..], &[c2.as_str()]].concat());
        let amend = of_kind(&list(&r, &mut s), "amend");
        assert_eq!(amend["held_elsewhere"], true, "{make:?}");
        repo.git(&remove);
    }
    // Another backup does not count either.
    repo.git(&["update-ref", "refs/project/backup/mine", &c2.to_string()]);
    let listed = list(&r, &mut s);
    assert!(
        listed
            .iter()
            .filter(|b| b["id"] == c2.to_string())
            .all(|b| b["held_elsewhere"] == false),
        "{listed:#?}"
    );
    assert_eq!(
        listed
            .iter()
            .find(|b| b["ref"] == "refs/project/backup/mine")
            .unwrap()["kind"],
        "other"
    );
}

/// A repo with an index backup (not in the journal) and an amend backup (in it).
fn two_backups() -> (Repo, Registry, Session) {
    let repo = Repo::new();
    repo.commit_file("a.txt", "1\n", "first");
    let (r, mut s) = open(&repo);
    repo.write("a.txt", "staged\n");
    repo.stage(&["a.txt"]);
    repo.write("a.txt", "worktree\n");
    run(&r, &mut s, "index.stage", json!({ "paths": ["a.txt"] }));
    run(
        &r,
        &mut s,
        "commit.create",
        json!({ "message": "first, amended", "amend": true }),
    );
    (repo, r, s)
}

#[test]
fn delete_by_name_needs_confirm_and_keeps_the_objects() {
    let (repo, r, mut s) = two_backups();
    let index = of_kind(&list(&r, &mut s), "index");
    let refs = json!([{ "ref": index["ref"], "id": index["id"] }]);
    let before = backup_refs(&repo);
    let err = r.run("backup.delete", &mut s, json!({ "refs": refs }));
    assert_eq!(key(err), "engine-backup-delete-confirm");
    assert_eq!(backup_refs(&repo), before, "nothing deleted");

    let out = run(
        &r,
        &mut s,
        "backup.delete",
        json!({ "refs": refs, "confirm": true }),
    );
    assert_eq!(out["deleted"], refs);
    assert_eq!(out["backups"].as_array().unwrap().len(), 1);
    assert!(!backup_refs(&repo).contains(index["ref"].as_str().unwrap()));
    // The object is still there (until gc): it can be recovered.
    let id = index["id"].as_str().unwrap();
    repo.git(&["cat-file", "-e", id]);
    run(
        &r,
        &mut s,
        "branch.create",
        json!({ "name": "saved", "start": id }),
    );
    assert_eq!(repo.rev("saved").to_string(), id);
}

#[test]
fn journal_backups_are_refused_by_name() {
    let (repo, r, mut s) = two_backups();
    let amend = of_kind(&list(&r, &mut s), "amend");
    assert_eq!(amend["in_journal"], true);
    let before = backup_refs(&repo);
    let err = r.run(
        "backup.delete",
        &mut s,
        json!({ "refs": [{ "ref": amend["ref"], "id": amend["id"] }], "confirm": true }),
    );
    assert_eq!(key(err), "engine-backup-in-journal");
    assert_eq!(backup_refs(&repo), before);
    // The undo it serves still works.
    run(&r, &mut s, "edit.undo", json!({}));
}

#[test]
fn delete_by_age() {
    let (repo, r, mut s) = two_backups();
    // The commit before the amend, made with the clock of the tests (2023).
    let first = of_kind(&list(&r, &mut s), "amend")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // A name with an old time, and one without a time (the commit date).
    repo.git(&[
        "update-ref",
        "refs/project/backup/amend-1600000000-000000000",
        &first,
    ]);
    repo.git(&["update-ref", "refs/project/backup/mine", &first]);
    let listed = list(&r, &mut s);
    let old = listed
        .iter()
        .find(|b| b["ref"] == "refs/project/backup/amend-1600000000-000000000")
        .unwrap();
    assert_eq!(old["created"], 1_600_000_000);
    assert_eq!(old["kind"], "amend");
    let mine = listed
        .iter()
        .find(|b| b["ref"] == "refs/project/backup/mine")
        .unwrap();
    assert_eq!(mine["kind"], "other");
    assert!(mine["created"].as_i64().unwrap() < 1_800_000_000);

    let err = r.run("backup.delete", &mut s, json!({ "older_than_days": 30 }));
    let shown = confirm_expected(&err);
    assert_eq!(key(err), "engine-backup-delete-confirm");
    let out = run(
        &r,
        &mut s,
        "backup.delete",
        json!({ "older_than_days": 30, "confirm": true, "expected": shown }),
    );
    let deleted: BTreeSet<&str> = out["deleted"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["ref"].as_str().unwrap())
        .collect();
    assert_eq!(
        deleted,
        BTreeSet::from([
            "refs/project/backup/amend-1600000000-000000000",
            "refs/project/backup/mine"
        ])
    );
    // The fresh ones (index, and the amend the journal names) stay.
    assert_eq!(backup_refs(&repo).lines().count(), 2);
    for kind in ["index", "amend"] {
        of_kind(&list(&r, &mut s), kind);
    }
}

#[test]
fn only_backup_refs_can_be_deleted() {
    let (repo, r, mut s) = two_backups();
    let main = repo.rev("main").to_string();
    let before = repo.git(&["for-each-ref", "--format=%(refname) %(objectname)"]);
    for name in [
        "refs/heads/main",
        "refs/project/backup/../heads/main",
        "refs/project/backup/x/../../../heads/main",
        "main",
        "refs/project/backup/",
        "refs/project/backupx",
    ] {
        let err = r.run(
            "backup.delete",
            &mut s,
            json!({ "refs": [{ "ref": name, "id": main }], "confirm": true }),
        );
        assert_eq!(key(err), "engine-backup-not-a-backup", "{name}");
    }
    // The backend refuses them too, before git.
    let err = repo
        .open()
        .delete_backups(&[("refs/heads/main".to_owned(), main.parse().unwrap())])
        .unwrap_err();
    assert!(matches!(err, EngineError::NotAllowed(_)), "{err}");
    assert_eq!(
        repo.git(&["for-each-ref", "--format=%(refname) %(objectname)"]),
        before
    );
}

#[test]
fn a_ref_moved_since_the_list_is_refused_and_nothing_is_deleted() {
    let (repo, r, mut s) = two_backups();
    let listed = list(&r, &mut s);
    let index = of_kind(&listed, "index");
    // A backup not in the journal, then moved by another process.
    let first = repo.rev("HEAD").to_string();
    repo.git(&["update-ref", "refs/project/backup/mine", &first]);
    let mine = list(&r, &mut s)
        .into_iter()
        .find(|b| b["ref"] == "refs/project/backup/mine")
        .unwrap();
    let index_id = index["id"].as_str().unwrap();
    repo.git(&["update-ref", "refs/project/backup/mine", index_id]);
    let before = backup_refs(&repo);
    let err = r.run(
        "backup.delete",
        &mut s,
        json!({ "refs": [
            { "ref": index["ref"], "id": index["id"] },
            { "ref": mine["ref"], "id": mine["id"] },
        ], "confirm": true }),
    );
    assert_eq!(key(err), "engine-backup-moved");
    assert_eq!(backup_refs(&repo), before);

    // Moved between the command's own check and the transaction: the backend gets the old id,
    // git's check under lock refuses, and the other ref is not deleted either.
    let index_ref = index["ref"].as_str().unwrap().to_owned();
    let err = repo
        .open()
        .delete_backups(&[
            (index_ref, index_id.parse().unwrap()),
            (
                "refs/project/backup/mine".to_owned(),
                first.parse().unwrap(),
            ),
        ])
        .unwrap_err();
    assert!(
        matches!(&err, EngineError::NotAllowed(m) if m.key() == "engine-backup-moved"),
        "{err}"
    );
    assert_eq!(backup_refs(&repo), before);
    // Gone: refused as well.
    repo.git(&["update-ref", "-d", "refs/project/backup/mine"]);
    let err = repo
        .open()
        .delete_backups(&[(
            "refs/project/backup/mine".to_owned(),
            first.parse().unwrap(),
        )])
        .unwrap_err();
    assert!(
        matches!(&err, EngineError::NotAllowed(m) if m.key() == "engine-backup-gone"),
        "{err}"
    );
}

#[test]
fn a_symbolic_ref_is_not_listed_and_its_target_never_deleted() {
    let (repo, r, mut s) = two_backups();
    repo.git(&[
        "symbolic-ref",
        "refs/project/backup/link",
        "refs/heads/main",
    ]);
    let main = repo.rev("main");
    assert!(
        list(&r, &mut s)
            .iter()
            .all(|b| b["ref"] != "refs/project/backup/link")
    );
    let err = r.run(
        "backup.delete",
        &mut s,
        json!({ "refs": [{ "ref": "refs/project/backup/link", "id": main.to_string() }], "confirm": true }),
    );
    assert_eq!(key(err), "engine-backup-gone");
    // Even straight to the backend: `no-deref`, main stays.
    let _ = repo
        .open()
        .delete_backups(&[("refs/project/backup/link".to_owned(), main)]);
    assert_eq!(repo.rev("refs/heads/main"), main);
}

#[test]
fn a_reference_transaction_hook_that_refuses_deletes_nothing() {
    let (repo, r, mut s) = two_backups();
    let hooks = repo.path().join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("reference-transaction");
    std::fs::write(
        &hook,
        "#!/bin/sh\n[ \"$1\" = prepared ] && { echo refused by hook >&2; exit 1; }\nexit 0\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let index = of_kind(&list(&r, &mut s), "index");
    let before = backup_refs(&repo);
    let err = r
        .run(
            "backup.delete",
            &mut s,
            json!({ "refs": [{ "ref": index["ref"], "id": index["id"] }], "confirm": true }),
        )
        .unwrap_err();
    assert!(err.to_string().contains("refused by hook"), "{err}");
    assert_eq!(backup_refs(&repo), before);
}

#[test]
fn stash_like_backups_are_applied_by_id() {
    let repo = Repo::new();
    repo.commit_file("a.txt", "1\n", "first");
    let (r, mut s) = open(&repo);
    // A dropped stash with an untracked file: three parents.
    repo.write("a.txt", "stashed\n");
    repo.write("new.txt", "untracked\n");
    let pushed = run(
        &r,
        &mut s,
        "stash.push",
        json!({ "include_untracked": true }),
    );
    run(
        &r,
        &mut s,
        "stash.drop",
        json!({ "index": 0, "expected": pushed["stash"]["id"], "confirm": true }),
    );
    // A discarded change.
    repo.write("a.txt", "discarded\n");
    run(
        &r,
        &mut s,
        "worktree.discard",
        json!({ "paths": ["a.txt"], "confirm": true }),
    );
    let listed = list(&r, &mut s);
    let stash = of_kind(&listed, "stash");
    let discard = of_kind(&listed, "discard");
    assert_eq!(stash["stash_like"], true);
    assert_eq!(discard["stash_like"], true);

    let out = run(&r, &mut s, "stash.apply", json!({ "rev": discard["id"] }));
    assert_eq!(out["conflicts"], json!([]));
    assert_eq!(out["stash"]["id"], discard["id"]);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("a.txt")).unwrap(),
        "discarded\n"
    );
    // Again over the change it brought back: refused, nothing written.
    let err = r.run("stash.apply", &mut s, json!({ "rev": discard["id"] }));
    assert_eq!(key(err), "engine-stash-blocked");
    repo.git(&["checkout", "--", "a.txt"]);

    let out = run(
        &r,
        &mut s,
        "stash.apply",
        json!({ "rev": stash["id"], "restore_index": true }),
    );
    assert_eq!(out["stash"]["untracked"], true);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("new.txt")).unwrap(),
        "untracked\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.path().join("a.txt")).unwrap(),
        "stashed\n"
    );
}

#[test]
fn commits_not_shaped_like_a_stash_are_refused() {
    let (repo, r, mut s) = two_backups();
    let listed = list(&r, &mut s);
    // A merge of a one-commit branch: the parents of a stash, not its subjects.
    repo.branch("x");
    repo.checkout("x");
    repo.commit_file("x.txt", "x\n", "x");
    repo.checkout("main");
    repo.git(&["merge", "--quiet", "--no-ff", "--no-edit", "x"]);
    let merge = repo.rev("HEAD");
    repo.git(&["reset", "--quiet", "--soft", "HEAD~1"]);
    let tag = repo.annotated_tag("t", "HEAD", "a tag");
    let not_stashes: Vec<String> = [
        of_kind(&listed, "index")["id"].as_str().unwrap().to_owned(),
        of_kind(&listed, "amend")["id"].as_str().unwrap().to_owned(),
        merge.to_string(),
        tag.to_string(),
        Oid::from_bytes([7; Oid::LEN]).to_string(),
    ]
    .into();
    let before = repo.git(&["status", "--porcelain"]);
    for id in &not_stashes {
        let err = r.run("stash.apply", &mut s, json!({ "rev": id }));
        assert_eq!(key(err), "engine-stash-not-stash-like", "{id}");
    }
    assert_eq!(repo.git(&["status", "--porcelain"]), before);
    // `rev` is for `stash.apply` only, and alone.
    let id = &not_stashes[0];
    for params in [
        json!({ "rev": id, "index": 1 }),
        json!({ "rev": id, "expected": id }),
    ] {
        assert_eq!(
            key(r.run("stash.apply", &mut s, params)),
            "engine-stash-rev-alone"
        );
    }
    assert_eq!(
        key(r.run("stash.pop", &mut s, json!({ "rev": id }))),
        "engine-stash-rev-alone"
    );
}

#[test]
fn odd_names_and_a_detached_head_or_a_merge_in_progress() {
    let (repo, r, mut s) = two_backups();
    let first = of_kind(&list(&r, &mut s), "amend")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // A name starting with `-` (git accepts it under refs/): never read as an option.
    repo.git(&["update-ref", "refs/project/backup/-x", &first]);
    repo.detach(repo.rev("HEAD"));
    let dash = list(&r, &mut s)
        .into_iter()
        .find(|b| b["ref"] == "refs/project/backup/-x")
        .unwrap();
    assert_eq!(dash["kind"], "other");
    let out = run(
        &r,
        &mut s,
        "backup.delete",
        json!({ "refs": [{ "ref": "refs/project/backup/-x", "id": first }], "confirm": true }),
    );
    assert_eq!(out["deleted"][0]["ref"], "refs/project/backup/-x");
    assert!(!backup_refs(&repo).contains("/-x"));

    // A stash-like backup is not applied during a merge, like a stash.
    repo.checkout("main");
    repo.write("a.txt", "discarded\n");
    run(
        &r,
        &mut s,
        "worktree.discard",
        json!({ "paths": ["a.txt"], "confirm": true }),
    );
    let discard = of_kind(&list(&r, &mut s), "discard");
    repo.diverge("t", "c.txt", "ours\n", "theirs\n");
    repo.conflict("t");
    let before = repo.git(&["status", "--porcelain"]);
    let err = r
        .run("stash.apply", &mut s, json!({ "rev": discard["id"] }))
        .unwrap_err();
    assert!(matches!(err, EngineError::NotAllowed(_)), "{err}");
    assert_eq!(repo.git(&["status", "--porcelain"]), before);
}

/// Points the operation record at `path` (JSON with a `"backup"` field) to a backup named with
/// an old time, created by hand on the same commit: the record of a stopped operation can then
/// be old enough for `older_than_days` (the names the app writes carry the time of now).
fn age_the_record(repo: &Repo, path: &str) -> (String, String) {
    let path = repo.path().join(path);
    let mut record: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let fresh = record["backup"].as_str().unwrap().to_owned();
    let id = repo.rev(&fresh).to_string();
    let kind = fresh
        .trim_start_matches("refs/project/backup/")
        .split('-')
        .next()
        .unwrap()
        .to_owned();
    let old = format!("refs/project/backup/{kind}-1600000000-000000000");
    repo.git(&["update-ref", &old, &id]);
    record["backup"] = json!(old);
    std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
    (old, id)
}

/// The backup the operation names: listed `in_operation`, refused by name, kept by age.
fn never_deleted_while_running(r: &Registry, s: &mut Session, repo: &Repo, old: &str, id: &str) {
    let listed = list(r, s);
    let entry = named(&listed, old);
    assert_eq!(entry["in_operation"], true, "{entry}");
    assert_eq!(entry["in_journal"], false, "{entry}");
    assert_eq!(entry["created"], 1_600_000_000);
    let before = backup_refs(repo);
    let err = r.run(
        "backup.delete",
        s,
        json!({ "refs": [{ "ref": old, "id": id }], "confirm": true }),
    );
    assert_eq!(key(err), "engine-backup-in-operation");
    let out = run(r, s, "backup.delete", json!({ "older_than_days": 1 }));
    assert_eq!(names(&out["deleted"]), BTreeSet::new());
    assert_eq!(names(&out["kept"]), BTreeSet::from([old.to_owned()]));
    assert_eq!(backup_refs(repo), before, "nothing deleted");
}

#[test]
fn the_backup_of_a_stopped_rebase_is_never_deleted() {
    let repo = Repo::new();
    let c1 = repo.commit_file("a.txt", "base\n", "base");
    let c2 = repo.commit_file("a.txt", "one\n", "one");
    let c3 = repo.commit_file("a.txt", "two\n", "two");
    let (r, mut s) = open(&repo);
    // `c3` before `c2`: a conflict on `a.txt`.
    let out = run(
        &r,
        &mut s,
        "rebase.start",
        json!({ "base": c1.to_string(), "steps": [
            { "action": "pick", "commit": c3.to_string() },
            { "action": "pick", "commit": c2.to_string() },
        ] }),
    );
    assert_eq!(out["in_progress"], true, "{out}");
    let fresh = out["backup"].as_str().unwrap().to_owned();
    assert_eq!(named(&list(&r, &mut s), &fresh)["in_operation"], true);
    let (old, id) = age_the_record(&repo, ".git/rebase-merge/project-rebase.json");
    assert_eq!(named(&list(&r, &mut s), &fresh)["in_operation"], false);
    never_deleted_while_running(&r, &mut s, &repo, &old, &id);
    // The continue finds it and the journal names it from then on.
    repo.write("a.txt", "two\n");
    run(&r, &mut s, "index.stage", json!({ "paths": ["a.txt"] }));
    let mut done = run(&r, &mut s, "rebase.continue", json!({}));
    while done["in_progress"] == true {
        repo.write("a.txt", "two\n");
        run(&r, &mut s, "index.stage", json!({ "paths": ["a.txt"] }));
        done = run(&r, &mut s, "rebase.continue", json!({}));
    }
    assert_eq!(done["backup"], old.as_str(), "{done}");
    let entry = named(&list(&r, &mut s), &old);
    assert_eq!(entry["in_operation"], false);
    assert_eq!(entry["in_journal"], true);
    assert_eq!(repo.rev(&old).to_string(), id);
}

#[test]
fn the_backup_of_a_stopped_squash_is_never_deleted() {
    let repo = Repo::new();
    repo.commit_file("a.txt", "1\n", "first");
    repo.diverge("theirs", "c.txt", "ours\n", "theirs\n");
    let (r, mut s) = open(&repo);
    let out = run(
        &r,
        &mut s,
        "merge.start",
        json!({ "rev": "theirs", "squash": true }),
    );
    assert_eq!(out["in_progress"], true, "{out}");
    let (old, id) = age_the_record(&repo, ".git/project-squash.json");
    never_deleted_while_running(&r, &mut s, &repo, &old, &id);
    // The abort leaves no operation: the backup is an ordinary one again (not in the journal).
    run(&r, &mut s, "merge.abort", json!({ "confirm": true }));
    let entry = named(&list(&r, &mut s), &old);
    assert_eq!(entry["in_operation"], false, "{entry}");
}

#[test]
fn by_age_only_the_set_shown_is_deleted() {
    let (repo, r, mut s) = two_backups();
    let first = of_kind(&list(&r, &mut s), "amend")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    repo.git(&[
        "update-ref",
        "refs/project/backup/amend-1600000000-000000000",
        &first,
    ]);
    let err = r.run("backup.delete", &mut s, json!({ "older_than_days": 30 }));
    let shown = confirm_expected(&err);
    // The text MCP and the CLI show has the list to pass back.
    let text = err.unwrap_err().to_string();
    assert!(text.contains("\"expected\": [{\"ref\""), "{text}");
    assert_eq!(
        shown,
        json!([{ "ref": "refs/project/backup/amend-1600000000-000000000", "id": first }])
    );
    // Another old backup appears after the confirmation: refused, nothing deleted.
    repo.git(&[
        "update-ref",
        "refs/project/backup/amend-1600000001-000000000",
        &first,
    ]);
    let before = backup_refs(&repo);
    let err = r.run(
        "backup.delete",
        &mut s,
        json!({ "older_than_days": 30, "confirm": true, "expected": shown }),
    );
    assert_eq!(key(err), "engine-backup-set-changed");
    let err = r.run(
        "backup.delete",
        &mut s,
        json!({ "older_than_days": 30, "confirm": true }),
    );
    assert_eq!(key(err), "engine-backup-expected-required");
    assert_eq!(backup_refs(&repo), before);
}

#[test]
fn a_backup_name_that_is_not_utf8_is_skipped() {
    let (repo, r, mut s) = two_backups();
    let first = of_kind(&list(&r, &mut s), "amend")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    repo.git(&[
        "update-ref",
        "refs/project/backup/amend-1600000000-000000000",
        &first,
    ]);
    // A loose ref whose name has a byte that is not UTF-8 (git accepts it).
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let dir = repo.path().join(".git/refs/project/backup");
        let name = std::ffi::OsStr::from_bytes(b"amend-\xff");
        std::fs::write(dir.join(name), format!("{first}\n")).unwrap();
        let raw = repo.git_output(&[
            "for-each-ref",
            "--format=%(refname)",
            "refs/project/backup/",
        ]);
        assert!(raw.stdout.contains(&0xff), "git lists it");
        let listed = list(&r, &mut s);
        assert!(
            listed
                .iter()
                .all(|b| !b["ref"].as_str().unwrap().contains('\u{fffd}')),
            "{listed:#?}"
        );
        let err = r.run("backup.delete", &mut s, json!({ "older_than_days": 30 }));
        let shown = confirm_expected(&err);
        let out = run(
            &r,
            &mut s,
            "backup.delete",
            json!({ "older_than_days": 30, "confirm": true, "expected": shown }),
        );
        assert_eq!(
            names(&out["deleted"]),
            BTreeSet::from(["refs/project/backup/amend-1600000000-000000000".to_owned()])
        );
        assert!(dir.join(name).exists(), "left alone");
    }
}

#[test]
fn the_tag_object_of_an_annotated_tag_counts_as_lost() {
    let repo = Repo::new();
    repo.commit_file("a.txt", "1\n", "first");
    repo.annotated_tag("rel", "HEAD", "Release notes");
    repo.tag("light", "HEAD");
    let (r, mut s) = open(&repo);
    run(
        &r,
        &mut s,
        "tag.delete",
        json!({ "name": "rel", "confirm": true }),
    );
    run(
        &r,
        &mut s,
        "tag.delete",
        json!({ "name": "light", "confirm": true }),
    );
    let listed = list(&r, &mut s);
    let tags: Vec<&Value> = listed
        .iter()
        .filter(|b| b["kind"] == "tag-delete")
        .collect();
    assert_eq!(tags.len(), 2);
    let annotated = tags
        .iter()
        .find(|b| b["subject"] == "Release notes")
        .unwrap();
    let light = tags.iter().find(|b| b["ref"] != annotated["ref"]).unwrap();
    // The commit is on `main`: the lightweight one is held, the tag object is not.
    assert_eq!(annotated["held_elsewhere"], false, "{annotated}");
    assert_eq!(light["held_elsewhere"], true, "{light}");
    // A new session (its journal does not name them): the confirmation counts one as lost.
    let (r, mut s) = open(&repo);
    let refs: Vec<Value> = [annotated, light]
        .iter()
        .map(|b| json!({ "ref": b["ref"], "id": b["id"] }))
        .collect();
    match r.run("backup.delete", &mut s, json!({ "refs": refs })) {
        Err(EngineError::ConfirmRequired { reason, .. }) => {
            let lost = reason.args().iter().find(|(n, _)| n == "lost").unwrap();
            assert_eq!(format!("{:?}", lost.1), "Number(1.0)");
        }
        other => panic!("{other:?}"),
    }
    // Recreated on the same tag object: held again.
    repo.git(&[
        "update-ref",
        "refs/tags/rel",
        annotated["id"].as_str().unwrap(),
    ]);
    let again = named(&list(&r, &mut s), annotated["ref"].as_str().unwrap());
    assert_eq!(again["held_elsewhere"], true, "{again}");
}

fn open_path(path: &str) -> (Registry, Session) {
    let r = Registry::builtin();
    let mut s = Session::new(Arc::new(Repo::opener()));
    r.run("repo.open", &mut s, json!({ "path": path })).unwrap();
    (r, s)
}

#[test]
fn a_rebase_stopped_in_a_linked_worktree_keeps_its_backup_from_every_session() {
    let repo = Repo::new();
    let c1 = repo.commit_file("a.txt", "base\n", "base");
    let c2 = repo.commit_file("a.txt", "one\n", "one");
    let c3 = repo.commit_file("a.txt", "two\n", "two");
    let dir = tempfile::tempdir().unwrap();
    let linked = dir.path().join("linked");
    let linked = linked.to_str().unwrap();
    let (r, mut s) = open(&repo);
    run(
        &r,
        &mut s,
        "worktree.add",
        json!({ "path": linked, "new_branch": "wt", "start": "main" }),
    );
    // The rebase stops on a conflict in the linked worktree.
    let (lr, mut ls) = open_path(linked);
    let out = run(
        &lr,
        &mut ls,
        "rebase.start",
        json!({ "base": c1.to_string(), "steps": [
            { "action": "pick", "commit": c3.to_string() },
            { "action": "pick", "commit": c2.to_string() },
        ] }),
    );
    assert_eq!(out["in_progress"], true, "{out}");
    let admin = std::fs::read_dir(repo.path().join(".git/worktrees"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name();
    let record = format!(
        ".git/worktrees/{}/rebase-merge/project-rebase.json",
        admin.to_str().unwrap()
    );
    let (old, id) = age_the_record(&repo, &record);
    // The session on the main worktree (no operation of its own) sees it as in use.
    assert_eq!(
        run(&r, &mut s, "repo.operation", json!({}))["operation"],
        Value::Null
    );
    never_deleted_while_running(&r, &mut s, &repo, &old, &id);
    // The session on the linked worktree too.
    assert_eq!(named(&list(&lr, &mut ls), &old)["in_operation"], true);

    // A record that cannot be parsed: nothing listed, nothing deleted, the file named.
    let path = repo.path().join(&record);
    let saved = std::fs::read(&path).unwrap();
    std::fs::write(&path, b"{ not json").unwrap();
    let before = backup_refs(&repo);
    let err = r.run("backup.list", &mut s, json!({})).unwrap_err();
    assert!(err.to_string().contains("project-rebase.json"), "{err}");
    assert_eq!(
        key(r.run("backup.delete", &mut s, json!({ "older_than_days": 1 }))),
        "engine-backup-record-unreadable"
    );
    assert_eq!(backup_refs(&repo), before);
    std::fs::write(&path, saved).unwrap();
    // Aborted in its worktree: an ordinary backup again.
    run(&lr, &mut ls, "rebase.abort", json!({ "confirm": true }));
    assert_eq!(named(&list(&r, &mut s), &old)["in_operation"], false);
}
