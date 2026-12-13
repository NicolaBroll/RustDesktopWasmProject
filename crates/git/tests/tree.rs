//! Integration tests of `repo.tree`, `file.show` and `file.restore` (S69) with the `CliBackend`
//! on real repos: tree of the root and of a folder, link and submodule entries, binary,
//! truncated and non-UTF-8 content, Git LFS pointer, non-UTF-8 names; restore of a clean file,
//! with local changes (backup with the old bytes), of a file deleted since, over an untracked
//! file, refusals (absent at rev, folder, submodule, unmerged, operation in progress, hidden
//! flags, missing confirm), CRLF with `core.autocrlf` and a `.gitattributes` filter, a name
//! starting with `-`, a link, failures (backup ref, the write after the backup), `index.lock`,
//! `.git` paths, `core.symlinks=false` / `core.fileMode=false`, filters in the plan, a large file.

mod common;

use common::{Repo, repo_with_merge_conflict};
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

fn bytes(repo: &Repo, file: &str) -> Vec<u8> {
    std::fs::read(repo.path().join(file)).unwrap()
}

fn restore(r: &Registry, s: &mut Session, path: &str, rev: &str) -> Result<Value, EngineError> {
    r.run(
        "file.restore",
        s,
        json!({ "path": path, "rev": rev, "confirm": true }),
    )
}

fn backups(repo: &Repo) -> String {
    repo.git(&[
        "for-each-ref",
        "--format=%(refname)",
        "refs/project/backup/",
    ])
}

fn invalid_key(result: Result<Value, EngineError>) -> String {
    match result {
        Err(EngineError::InvalidParams { reason, .. }) => reason.key().to_owned(),
        other => panic!("{other:?}"),
    }
}

fn not_allowed_key(result: Result<Value, EngineError>) -> String {
    match result {
        Err(EngineError::NotAllowed(m)) => m.key().to_owned(),
        other => panic!("{other:?}"),
    }
}

/// A gitlink `sub` (a commit of another repository) added to the index.
fn add_gitlink(repo: &Repo, path: &str) {
    let other = Repo::new();
    let id = other.commit_file("x", "x\n", "x");
    repo.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("160000,{id},{path}"),
    ]);
}

#[test]
fn tree_of_the_root_and_of_a_folder() {
    let repo = Repo::new();
    repo.write("b.txt", "bee\n");
    repo.write("dir/one.txt", "1\n");
    repo.write("dir/deep/two.txt", "22\n");
    repo.write("a-dir/x", "x");
    #[cfg(unix)]
    std::os::unix::fs::symlink("b.txt", repo.path().join("link")).unwrap();
    repo.git(&["add", "-A"]);
    add_gitlink(&repo, "sub");
    let head = repo.commit("first");
    let (r, mut s) = open(&repo);

    let out = run(&r, &mut s, "repo.tree", json!({ "rev": "HEAD" }));
    assert_eq!(out["rev"], head.to_string());
    assert_eq!(out["path"], Value::Null);
    let entries = out["entries"].as_array().unwrap();
    let names: Vec<&str> = entries
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    let kinds: Vec<&str> = entries
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    if cfg!(unix) {
        assert_eq!(names, ["a-dir", "dir", "b.txt", "link", "sub"]);
        assert_eq!(kinds, ["dir", "dir", "file", "symlink", "submodule"]);
        assert_eq!(entries[3]["mode"], 0o120000);
        assert_eq!(entries[3]["size"], 5);
    } else {
        assert_eq!(names, ["a-dir", "dir", "b.txt", "sub"]);
        assert_eq!(kinds, ["dir", "dir", "file", "submodule"]);
    }
    assert_eq!(entries[0]["mode"], 0o040000);
    assert!(entries[0].get("size").is_none());
    let b = entries.iter().find(|e| e["name"] == "b.txt").unwrap();
    assert_eq!(b["size"], 4);
    assert_eq!(b["mode"], 0o100644);
    assert_eq!(b["oid"], repo.git(&["rev-parse", "HEAD:b.txt"]));
    let sub = entries.iter().find(|e| e["name"] == "sub").unwrap();
    assert_eq!(sub["kind"], "submodule");
    assert!(sub.get("size").is_none());

    let out = run(
        &r,
        &mut s,
        "repo.tree",
        json!({ "rev": "main", "path": "dir" }),
    );
    assert_eq!(out["path"], "dir");
    let entries = out["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["path"], "dir/deep");
    assert_eq!(entries[0]["kind"], "dir");
    assert_eq!(entries[1]["path"], "dir/one.txt");
    assert_eq!(entries[1]["name"], "one.txt");
    let out = run(
        &r,
        &mut s,
        "repo.tree",
        json!({ "rev": "HEAD", "path": "dir/deep" }),
    );
    assert_eq!(out["entries"][0]["path"], "dir/deep/two.txt");

    // Errors.
    assert_eq!(
        invalid_key(r.run(
            "repo.tree",
            &mut s,
            json!({ "rev": "HEAD", "path": "b.txt" })
        )),
        "engine-file-not-a-folder"
    );
    assert_eq!(
        invalid_key(r.run("repo.tree", &mut s, json!({ "rev": "HEAD", "path": "sub" }))),
        "engine-file-not-a-folder"
    );
    assert_eq!(
        invalid_key(r.run(
            "repo.tree",
            &mut s,
            json!({ "rev": "HEAD", "path": "nope" })
        )),
        "engine-file-missing-at"
    );
    for rev in ["nope", "--all", "HEAD:b.txt"] {
        assert!(
            matches!(
                r.run("repo.tree", &mut s, json!({ "rev": rev })),
                Err(EngineError::UnknownRev(_))
            ),
            "{rev}"
        );
    }
}

/// A pathspec character in a folder name is taken literally.
#[test]
fn tree_of_a_folder_with_a_glob_name() {
    let repo = Repo::new();
    repo.write("d*/x", "1");
    repo.write("dz/y", "2");
    repo.git(&["add", "-A"]);
    repo.commit("first");
    let (r, mut s) = open(&repo);
    let out = run(
        &r,
        &mut s,
        "repo.tree",
        json!({ "rev": "HEAD", "path": "d*" }),
    );
    let entries = out["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["path"], "d*/x");
}

#[test]
fn show_text_binary_truncated_lfs_and_no_filters() {
    let repo = Repo::new();
    repo.write("t.txt", "hello\nworld\n");
    std::fs::write(repo.path().join("bin.dat"), b"PK\x00\x01\x02binary").unwrap();
    repo.write("big.txt", &"0123456789".repeat(150_000));
    std::fs::write(repo.path().join("latin1.txt"), b"caf\xe9\n").unwrap();
    repo.write(
        "model.bin",
        "version https://git-lfs.github.com/spec/v1\noid sha256:4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393\nsize 12345\n",
    );
    repo.write(".gitattributes", "*.up filter=up\n");
    repo.git(&["config", "filter.up.clean", "tr A-Z a-z"]);
    repo.git(&["config", "filter.up.smudge", "tr a-z A-Z"]);
    repo.write("f.up", "Mixed\n");
    repo.git(&["add", "-A"]);
    add_gitlink(&repo, "sub");
    let head = repo.commit("first");
    let (r, mut s) = open(&repo);
    let show = |s: &mut Session, params: Value| run(&r, s, "file.show", params);

    let out = show(&mut s, json!({ "rev": "HEAD", "path": "t.txt" }));
    assert_eq!(out["text"], "hello\nworld\n");
    assert_eq!(out["size"], 12);
    assert_eq!(out["binary"], false);
    assert_eq!(out["truncated"], false);
    assert_eq!(out["rev"], head.to_string());
    assert_eq!(out["mode"], 0o100644);
    assert!(out.get("lossy").is_none() && out.get("lfs_pointer").is_none());

    let out = show(&mut s, json!({ "rev": "HEAD", "path": "bin.dat" }));
    assert_eq!(out["binary"], true);
    assert!(out.get("text").is_none());
    assert_eq!(out["size"], 11);

    // Default limit 1 MiB.
    let out = show(&mut s, json!({ "rev": "HEAD", "path": "big.txt" }));
    assert_eq!(out["truncated"], true);
    assert_eq!(out["size"], 1_500_000);
    assert_eq!(out["text"].as_str().unwrap().len(), 1 << 20);
    let out = show(
        &mut s,
        json!({ "rev": "HEAD", "path": "big.txt", "max_bytes": 12 }),
    );
    assert_eq!(out["text"], "012345678901");
    let out = show(
        &mut s,
        json!({ "rev": "HEAD", "path": "t.txt", "max_bytes": 12 }),
    );
    assert_eq!(out["truncated"], false);
    let out = show(
        &mut s,
        json!({ "rev": "HEAD", "path": "t.txt", "max_bytes": 0 }),
    );
    assert_eq!(out["truncated"], true);
    assert_eq!(out["text"], "");

    let out = show(&mut s, json!({ "rev": "HEAD", "path": "latin1.txt" }));
    assert_eq!(out["lossy"], true);
    assert_eq!(out["text"], "caf\u{fffd}\n");

    let out = show(&mut s, json!({ "rev": "HEAD", "path": "model.bin" }));
    assert_eq!(out["lfs_pointer"], true);
    assert!(out["text"].as_str().unwrap().starts_with("version "));

    // As stored: no smudge filter.
    let out = show(&mut s, json!({ "rev": "HEAD", "path": "f.up" }));
    assert_eq!(out["text"], "mixed\n");
    assert_eq!(bytes(&repo, "f.up"), b"Mixed\n");

    for (params, key) in [
        (
            json!({ "rev": "HEAD", "path": "sub" }),
            "engine-file-not-a-file",
        ),
        (
            json!({ "rev": "HEAD", "path": "nope" }),
            "engine-file-missing-at",
        ),
        (
            json!({ "rev": "HEAD", "path": "t.txt", "max_bytes": 16_777_217 }),
            "engine-file-show-too-large",
        ),
    ] {
        assert_eq!(invalid_key(r.run("file.show", &mut s, params)), key);
    }
}

#[cfg(unix)]
#[test]
fn non_utf8_name_in_tree_show_and_restore() {
    use std::os::unix::ffi::OsStrExt;
    let name = common::NON_UTF8_NAME;
    let repo = Repo::new();
    let full = repo.path().join(std::ffi::OsStr::from_bytes(name));
    if std::fs::write(&full, b"v1\n").is_err() {
        // A file system that refuses non-UTF-8 names.
        return;
    }
    repo.git(&["add", "-A"]);
    repo.commit("first");
    std::fs::write(&full, b"v2\n").unwrap();
    repo.git(&["add", "-A"]);
    repo.commit("second");
    std::fs::write(&full, b"local\n").unwrap();
    let (r, mut s) = open(&repo);

    let out = run(&r, &mut s, "repo.tree", json!({ "rev": "HEAD" }));
    let as_bytes: Vec<u8> = name.to_vec();
    assert_eq!(out["entries"][0]["name"], json!(as_bytes));
    assert_eq!(out["entries"][0]["path"], json!(as_bytes));
    let out = run(
        &r,
        &mut s,
        "file.show",
        json!({ "rev": "HEAD~1", "path": as_bytes }),
    );
    assert_eq!(out["text"], "v1\n");
    assert_eq!(out["path"], json!(as_bytes));

    let out = r
        .run(
            "file.restore",
            &mut s,
            json!({ "path": as_bytes, "rev": "HEAD~1", "confirm": true }),
        )
        .unwrap();
    assert_eq!(out["path"], json!(as_bytes));
    assert_eq!(out["local"], "modified");
    assert_eq!(std::fs::read(&full).unwrap(), b"v1\n");
    let backup = out["backup"].as_str().unwrap();
    let tree = repo
        .git_output(&["ls-tree", "-z", "--name-only", backup])
        .stdout;
    assert_eq!(tree, [name, b"\0"].concat());
    let saved = repo.git_output(&["cat-file", "blob", &format!("{backup}:cafe\u{fffd}.txt")]);
    // The name is not UTF-8: the blob is found through the tree instead.
    assert!(!saved.status.success());
    let listed = repo.git(&["ls-tree", backup]);
    let oid = listed.split_whitespace().nth(2).unwrap();
    assert_eq!(repo.git(&["cat-file", "blob", oid]), "local");
}

#[test]
fn restore_of_a_clean_file_writes_the_worktree_only() {
    let repo = Repo::new();
    repo.commit_file("f.txt", "one\n", "first");
    repo.commit_file("f.txt", "two\n", "second");
    let index = repo.git(&["ls-files", "-s"]);
    let (r, mut s) = open(&repo);

    let err = r
        .run(
            "file.restore",
            &mut s,
            json!({ "path": "f.txt", "rev": "HEAD~1" }),
        )
        .unwrap_err();
    match &err {
        EngineError::ConfirmRequired {
            command, reason, ..
        } => {
            assert_eq!(*command, "file.restore");
            assert!(reason.to_string().contains("nothing is lost"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(bytes(&repo, "f.txt"), b"two\n");

    let out = restore(&r, &mut s, "f.txt", "HEAD~1").unwrap();
    assert_eq!(out["local"], "clean");
    assert_eq!(out["backup"], Value::Null);
    assert_eq!(out["warnings"], json!([]));
    assert_eq!(out["oid"], repo.git(&["rev-parse", "HEAD~1:f.txt"]));
    assert_eq!(bytes(&repo, "f.txt"), b"one\n");
    assert_eq!(repo.git(&["ls-files", "-s"]), index);
    assert_eq!(repo.git(&["status", "--porcelain"]), " M f.txt");
    assert_eq!(out["status"]["entries"][0]["worktree"], "Modified");
    assert_eq!(backups(&repo), "");
    // Not in the journal.
    let history = run(&r, &mut s, "edit.history", json!({}));
    assert_eq!(history["done"], json!([]));
}

#[test]
fn restore_with_local_changes_saves_them_first() {
    let repo = Repo::new();
    repo.commit_file("f.txt", "one\n", "first");
    repo.commit_file("f.txt", "two\n", "second");
    repo.write("f.txt", "staged\n");
    repo.stage(&["f.txt"]);
    repo.write("f.txt", "mine, not staged\n");
    let index = repo.git(&["ls-files", "-s"]);
    // Signing that would fail and a detached HEAD change nothing: the backup is never signed.
    repo.git(&["config", "commit.gpgsign", "true"]);
    repo.git(&["config", "gpg.program", "false"]);
    repo.git(&["checkout", "--quiet", "--detach"]);
    let (r, mut s) = open(&repo);

    let err = r
        .run(
            "file.restore",
            &mut s,
            json!({ "path": "f.txt", "rev": "HEAD~1" }),
        )
        .unwrap_err();
    assert!(
        matches!(&err, EngineError::ConfirmRequired { reason, .. } if reason.to_string().contains("backup")),
        "{err}"
    );
    assert_eq!(backups(&repo), "");

    let out = restore(&r, &mut s, "f.txt", "HEAD~1").unwrap();
    assert_eq!(out["local"], "modified");
    let backup = out["backup"].as_str().unwrap();
    assert!(
        backup.starts_with("refs/project/backup/discard-"),
        "{backup}"
    );
    assert_eq!(backups(&repo), backup);
    assert_eq!(
        repo.git(&["show", &format!("{backup}:f.txt")]),
        "mine, not staged"
    );
    assert_eq!(bytes(&repo, "f.txt"), b"one\n");
    // The staged version stays.
    assert_eq!(repo.git(&["ls-files", "-s"]), index);
    assert_eq!(repo.git(&["status", "--porcelain"]), "MM f.txt");
    // `backup.list` sees it as a discard backup.
    let list = run(&r, &mut s, "backup.list", json!({}));
    assert_eq!(list["backups"][0]["kind"], "discard");
}

#[test]
fn restore_of_a_file_deleted_since_and_over_an_untracked_file() {
    let repo = Repo::new();
    repo.commit_file("gone.txt", "old\n", "first");
    repo.git(&["rm", "--quiet", "gone.txt"]);
    repo.commit("delete");
    let (r, mut s) = open(&repo);

    let out = restore(&r, &mut s, "gone.txt", "HEAD~1").unwrap();
    assert_eq!(out["local"], "absent");
    assert_eq!(out["backup"], Value::Null);
    assert_eq!(bytes(&repo, "gone.txt"), b"old\n");
    assert_eq!(repo.git(&["status", "--porcelain"]), "?? gone.txt");

    // Now it is untracked with other bytes: saved first.
    std::fs::write(repo.path().join("gone.txt"), b"untracked\r\nbytes").unwrap();
    let out = restore(&r, &mut s, "gone.txt", "HEAD~1").unwrap();
    assert_eq!(out["local"], "untracked");
    let backup = out["backup"].as_str().unwrap();
    let saved = repo.git_output(&["cat-file", "blob", &format!("{backup}:gone.txt")]);
    assert_eq!(saved.stdout, b"untracked\r\nbytes");
    assert_eq!(bytes(&repo, "gone.txt"), b"old\n");

    // An ignored file too.
    repo.write(".git/info/exclude", "gone.txt\n");
    repo.write("gone.txt", "ignored\n");
    let out = restore(&r, &mut s, "gone.txt", "HEAD~1").unwrap();
    assert_eq!(out["local"], "untracked");
    assert!(out["backup"].is_string());
    assert_eq!(bytes(&repo, "gone.txt"), b"old\n");
}

#[test]
fn restore_refusals_write_nothing() {
    let repo = Repo::new();
    repo.write("f.txt", "one\n");
    repo.write("dir/x.txt", "x\n");
    repo.git(&["add", "-A"]);
    add_gitlink(&repo, "sub");
    repo.commit("first");
    repo.write("f.txt", "local\n");
    repo.write("new.txt", "untracked\n");
    let (r, mut s) = open(&repo);
    let status = repo.git(&["status", "--porcelain"]);

    assert_eq!(
        invalid_key(restore(&r, &mut s, "new.txt", "HEAD")),
        "engine-file-missing-at"
    );
    assert_eq!(
        invalid_key(restore(&r, &mut s, "dir", "HEAD")),
        "engine-file-not-a-file"
    );
    assert_eq!(
        invalid_key(restore(&r, &mut s, "sub", "HEAD")),
        "engine-file-not-a-file"
    );
    for bad in ["../f.txt", "/etc/passwd", "dir/../f.txt", "./f.txt", ""] {
        assert_eq!(
            invalid_key(restore(&r, &mut s, bad, "HEAD")),
            if bad.is_empty() {
                "engine-path-empty"
            } else {
                "engine-path-not-relative"
            },
            "{bad}"
        );
    }
    assert!(matches!(
        restore(&r, &mut s, "f.txt", "nope"),
        Err(EngineError::UnknownRev(_))
    ));
    assert!(matches!(
        r.run(
            "file.restore",
            &mut s,
            json!({ "path": "f.txt", "rev": "HEAD", "confirm": true, "force": true })
        ),
        Err(EngineError::InvalidParams { .. })
    ));
    assert_eq!(repo.git(&["status", "--porcelain"]), status);
    assert_eq!(bytes(&repo, "f.txt"), b"local\n");
    assert_eq!(backups(&repo), "");
}

#[test]
fn restore_refused_for_a_submodule_or_a_folder_in_the_worktree() {
    let repo = Repo::new();
    repo.commit_file("sub", "a file once\n", "first");
    repo.commit_file("d", "a file once\n", "file d");
    repo.git(&["rm", "--quiet", "--cached", "sub", "d"]);
    std::fs::remove_file(repo.path().join("sub")).unwrap();
    std::fs::remove_file(repo.path().join("d")).unwrap();
    add_gitlink(&repo, "sub");
    repo.write("d/inside.txt", "mine\n");
    repo.commit("now a submodule");
    let (r, mut s) = open(&repo);
    assert_eq!(
        not_allowed_key(restore(&r, &mut s, "sub", "HEAD~1")),
        "engine-file-restore-submodule-here"
    );
    // `d` is a folder in the worktree: restoring the file would delete what is in it.
    assert_eq!(
        not_allowed_key(restore(&r, &mut s, "d", "HEAD~1")),
        "engine-discard-in-the-way-git"
    );
    assert_eq!(bytes(&repo, "d/inside.txt"), b"mine\n");
    assert_eq!(backups(&repo), "");
}

#[test]
fn restore_refused_during_an_operation_and_on_an_unmerged_path() {
    let repo = repo_with_merge_conflict();
    let (r, mut s) = open(&repo);
    assert_eq!(
        not_allowed_key(restore(&r, &mut s, "a.txt", "HEAD")),
        "engine-operation-in-progress"
    );
    // Without the merge state the path is still unmerged.
    for file in ["MERGE_HEAD", "MERGE_MSG", "MERGE_MODE"] {
        let _ = std::fs::remove_file(repo.path().join(".git").join(file));
    }
    let worktree = bytes(&repo, "a.txt");
    assert_eq!(
        not_allowed_key(restore(&r, &mut s, "a.txt", "HEAD")),
        "engine-file-restore-unmerged"
    );
    assert_eq!(bytes(&repo, "a.txt"), worktree);
    assert_eq!(backups(&repo), "");
}

#[test]
fn restore_refused_for_hidden_flags() {
    let repo = Repo::new();
    repo.commit_file("f.txt", "one\n", "first");
    repo.commit_file("g.txt", "one\n", "second");
    repo.write("f.txt", "hidden change\n");
    repo.git(&["update-index", "--assume-unchanged", "f.txt"]);
    repo.git(&["update-index", "--skip-worktree", "g.txt"]);
    let (r, mut s) = open(&repo);
    for path in ["f.txt", "g.txt"] {
        assert_eq!(
            not_allowed_key(restore(&r, &mut s, path, "HEAD")),
            "engine-file-restore-hidden"
        );
    }
    assert_eq!(bytes(&repo, "f.txt"), b"hidden change\n");
}

#[test]
fn restore_applies_autocrlf_and_filters() {
    let repo = Repo::new();
    repo.write(".gitattributes", "*.up filter=up\n");
    repo.git(&["config", "filter.up.clean", "tr A-Z a-z"]);
    repo.git(&["config", "filter.up.smudge", "tr a-z A-Z"]);
    repo.write("f.up", "hello\n");
    repo.write("t.txt", "a\nb\n");
    repo.git(&["add", "-A"]);
    repo.commit("first");
    repo.write("f.up", "changed\n");
    repo.git(&["config", "core.autocrlf", "true"]);
    std::fs::remove_file(repo.path().join("t.txt")).unwrap();
    let (r, mut s) = open(&repo);

    let out = restore(&r, &mut s, "f.up", "HEAD").unwrap();
    assert_eq!(out["local"], "modified");
    // `core.autocrlf=true` applies to it too.
    assert_eq!(bytes(&repo, "f.up"), b"HELLO\r\n");
    assert_eq!(out["warnings"], json!([]));
    let out = restore(&r, &mut s, "t.txt", "HEAD").unwrap();
    assert_eq!(out["local"], "absent");
    assert_eq!(bytes(&repo, "t.txt"), b"a\r\nb\r\n");
    assert_eq!(out["warnings"], json!([]));
}

/// A file git calls clean whose bytes git would not write back (a `clean` filter that does not
/// round-trip): it is saved like a changed file.
#[test]
fn restore_saves_bytes_git_would_not_write_back() {
    let repo = Repo::new();
    repo.write(".gitattributes", "*.low filter=low\n");
    repo.git(&["config", "filter.low.clean", "tr A-Z a-z"]);
    repo.git(&["config", "filter.low.smudge", "cat"]);
    repo.write("t.low", "hello\n");
    repo.git(&["add", "-A"]);
    repo.commit("first");
    repo.write("t.low", "HeLLo\n");
    // The cleaned bytes are the index's: no change for git.
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
    let (r, mut s) = open(&repo);
    let out = restore(&r, &mut s, "t.low", "HEAD").unwrap();
    assert_eq!(out["local"], "modified");
    let backup = out["backup"].as_str().unwrap();
    let saved = repo.git_output(&["cat-file", "blob", &format!("{backup}:t.low")]);
    assert_eq!(saved.stdout, b"HeLLo\n");
    assert_eq!(bytes(&repo, "t.low"), b"hello\n");
}

#[test]
fn restore_of_names_with_a_dash_and_spaces() {
    let repo = Repo::new();
    repo.commit_file("-n.txt", "one\n", "first");
    repo.commit_file("-n.txt", "two\n", "second");
    repo.write("-n.txt", "mine\n");
    let (r, mut s) = open(&repo);
    let out = run(
        &r,
        &mut s,
        "file.show",
        json!({ "rev": "HEAD~1", "path": "-n.txt" }),
    );
    assert_eq!(out["text"], "one\n");
    let out = restore(&r, &mut s, "-n.txt", "HEAD~1").unwrap();
    assert_eq!(out["local"], "modified");
    assert_eq!(bytes(&repo, "-n.txt"), b"one\n");
    repo.commit_file("a b.txt", "spaced\n", "spaces");
    repo.write("a b.txt", "changed\n");
    let out = restore(&r, &mut s, "a b.txt", "HEAD").unwrap();
    assert_eq!(out["local"], "modified");
    assert_eq!(bytes(&repo, "a b.txt"), b"spaced\n");
}

#[cfg(unix)]
#[test]
fn restore_of_a_link() {
    let repo = Repo::new();
    repo.commit_file("target", "t\n", "first");
    std::os::unix::fs::symlink("target", repo.path().join("link")).unwrap();
    repo.stage(&["link"]);
    repo.commit("link");
    std::fs::remove_file(repo.path().join("link")).unwrap();
    std::os::unix::fs::symlink("elsewhere", repo.path().join("link")).unwrap();
    let (r, mut s) = open(&repo);
    let out = run(
        &r,
        &mut s,
        "file.show",
        json!({ "rev": "HEAD", "path": "link" }),
    );
    assert_eq!(out["text"], "target");
    assert_eq!(out["mode"], 0o120000);
    let out = restore(&r, &mut s, "link", "HEAD").unwrap();
    assert_eq!(out["local"], "modified");
    let backup = out["backup"].as_str().unwrap();
    let saved = repo.git(&["ls-tree", backup, "link"]);
    assert!(saved.starts_with("120000 "), "{saved}");
    assert_eq!(repo.git(&["show", &format!("{backup}:link")]), "elsewhere");
    let target = std::fs::read_link(repo.path().join("link")).unwrap();
    assert_eq!(target, std::path::Path::new("target"));
}

#[test]
fn backup_failure_writes_nothing() {
    let repo = Repo::new();
    repo.commit_file("f.txt", "one\n", "first");
    repo.write("f.txt", "mine\n");
    // A file where the backup namespace should be: `update-ref` cannot create the ref.
    repo.write(".git/refs/project/backup", "in the way\n");
    let (r, mut s) = open(&repo);
    let err = restore(&r, &mut s, "f.txt", "HEAD").unwrap_err();
    assert!(!matches!(err, EngineError::ConfirmRequired { .. }), "{err}");
    assert_eq!(bytes(&repo, "f.txt"), b"mine\n");
}

#[test]
fn failure_after_the_backup_names_it() {
    let repo = Repo::new();
    repo.write(".gitattributes", "*.up filter=bad\n");
    repo.commit_file(".gitattributes", "*.up filter=bad\n", "attributes");
    repo.write("f.up", "hello\n");
    repo.stage(&["f.up"]);
    repo.commit("f");
    repo.git(&["rm", "--quiet", "--cached", "f.up"]);
    repo.commit("untrack");
    repo.write("f.up", "untracked now\n");
    // Smudge fails, and the filter is required: `git restore` fails.
    repo.git(&["config", "filter.bad.smudge", "false"]);
    repo.git(&["config", "filter.bad.required", "true"]);
    let (r, mut s) = open(&repo);
    let err = restore(&r, &mut s, "f.up", "HEAD~1").unwrap_err();
    let text = err.to_string();
    let backup = backups(&repo);
    assert!(
        backup.starts_with("refs/project/backup/discard-"),
        "{backup}"
    );
    assert!(text.contains(&backup), "{text}");
    let saved = repo.git(&["show", &format!("{backup}:f.up")]);
    assert_eq!(saved, "untracked now");
    // The file is back as it was.
    assert_eq!(bytes(&repo, "f.up"), b"untracked now\n");
}

/// A held `index.lock` (another git process at work) is refused before any backup.
#[test]
fn index_lock_is_refused_before_the_backup() {
    let repo = Repo::new();
    repo.commit_file("f.txt", "one\n", "first");
    repo.write("f.txt", "mine\n");
    repo.write(".git/index.lock", "");
    let (r, mut s) = open(&repo);
    for confirm in [false, true] {
        let err = r
            .run(
                "file.restore",
                &mut s,
                json!({ "path": "f.txt", "rev": "HEAD", "confirm": confirm }),
            )
            .unwrap_err();
        assert!(matches!(err, EngineError::IndexLocked { .. }), "{err}");
    }
    assert_eq!(backups(&repo), "");
    assert_eq!(bytes(&repo, "f.txt"), b"mine\n");
}

/// A crafted commit with `.git/config` in its tree: refused before anything else.
#[test]
fn paths_inside_git_are_refused() {
    let repo = Repo::new();
    repo.commit_file("f.txt", "one\n", "first");
    let blob = git_stdin(
        &repo,
        &["hash-object", "-w", "--stdin"],
        "[core]\n\thooksPath = /tmp/evil\n",
    );
    let mktree = |entries: String| git_stdin(&repo, &["mktree", "-z"], &entries);
    let inner = mktree(format!("100644 blob {blob}\tconfig\0"));
    let root = mktree(format!("040000 tree {inner}\t.git\0"));
    let commit = repo.git(&["commit-tree", "-m", "evil", &root]);
    let config = bytes(&repo, ".git/config");
    let (r, mut s) = open(&repo);
    // The tree shows it, the restore refuses it.
    let out = run(&r, &mut s, "repo.tree", json!({ "rev": commit }));
    assert_eq!(out["entries"][0]["name"], ".git");
    for (path, confirm) in [
        (".git/config", false),
        (".git/config", true),
        (".GIT/config", true),
    ] {
        assert_eq!(
            invalid_key(r.run(
                "file.restore",
                &mut s,
                json!({ "path": path, "rev": commit, "confirm": confirm })
            )),
            "engine-file-restore-git-dir"
        );
    }
    assert_eq!(bytes(&repo, ".git/config"), config);
    assert_eq!(backups(&repo), "");
}

/// With `core.symlinks=false` a tracked link is a file with the target: clean, no backup, no
/// warning. With `core.fileMode=false` the backup keeps the index mode (`100755`).
#[cfg(unix)]
#[test]
fn symlinks_and_file_mode_off_follow_git() {
    use std::os::unix::fs::PermissionsExt;
    let repo = Repo::new();
    repo.commit_file("target", "t\n", "first");
    std::os::unix::fs::symlink("target", repo.path().join("link")).unwrap();
    repo.write("run.sh", "echo 1\n");
    std::fs::set_permissions(
        repo.path().join("run.sh"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    repo.git(&["add", "-A"]);
    repo.commit("link and script");
    repo.git(&["config", "core.symlinks", "false"]);
    repo.git(&["config", "core.fileMode", "false"]);
    std::fs::remove_file(repo.path().join("link")).unwrap();
    repo.git(&["checkout", "--", "link"]);
    assert!(
        !std::fs::symlink_metadata(repo.path().join("link"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
    let (r, mut s) = open(&repo);
    let out = restore(&r, &mut s, "link", "HEAD").unwrap();
    assert_eq!(out["local"], "clean");
    assert_eq!(out["backup"], Value::Null);
    assert_eq!(out["warnings"], json!([]));
    assert_eq!(bytes(&repo, "link"), b"target");

    // The executable bit is gone on disk, the content changed: the backup has 100755.
    std::fs::write(repo.path().join("run.sh"), "echo 2\n").unwrap();
    std::fs::set_permissions(
        repo.path().join("run.sh"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let out = restore(&r, &mut s, "run.sh", "HEAD").unwrap();
    assert_eq!(out["local"], "modified");
    let backup = out["backup"].as_str().unwrap();
    let saved = repo.git(&["ls-tree", backup, "run.sh"]);
    assert!(saved.starts_with("100755 "), "{saved}");
    assert_eq!(out["warnings"], json!([]));
}

/// The plan runs no checkout filter for a path without conversions; with a filter attribute
/// it does (documented).
#[test]
fn the_plan_runs_filters_only_where_they_apply() {
    let repo = Repo::new();
    repo.write(".gitattributes", "*.up filter=trap\n");
    repo.git(&["config", "filter.trap.clean", "cat"]);
    repo.git(&["config", "filter.trap.smudge", "touch smudged && cat"]);
    repo.write("t.txt", "plain\n");
    repo.write("f.up", "filtered\n");
    repo.git(&["add", "-A"]);
    repo.commit("first");
    let _ = std::fs::remove_file(repo.path().join("smudged"));
    let (r, mut s) = open(&repo);
    let err = r
        .run(
            "file.restore",
            &mut s,
            json!({ "path": "t.txt", "rev": "HEAD" }),
        )
        .unwrap_err();
    assert!(matches!(err, EngineError::ConfirmRequired { .. }), "{err}");
    assert!(!repo.path().join("smudged").exists());
    let err = r
        .run(
            "file.restore",
            &mut s,
            json!({ "path": "f.up", "rev": "HEAD" }),
        )
        .unwrap_err();
    assert!(matches!(err, EngineError::ConfirmRequired { .. }), "{err}");
    assert!(repo.path().join("smudged").exists());
}

/// A large untracked file at the path is saved and replaced without being read into memory
/// by the app (git reads it for the backup).
#[test]
fn a_large_file_at_the_path() {
    let repo = Repo::new();
    repo.commit_file("big.bin", "small\n", "first");
    repo.git(&["rm", "--quiet", "--cached", "big.bin"]);
    repo.commit("untrack");
    let file = std::fs::File::create(repo.path().join("big.bin")).unwrap();
    file.set_len(64 << 20).unwrap();
    drop(file);
    let (r, mut s) = open(&repo);
    let out = restore(&r, &mut s, "big.bin", "HEAD~1").unwrap();
    assert_eq!(out["local"], "untracked");
    let backup = out["backup"].as_str().unwrap();
    let size = repo.git(&["cat-file", "-s", &format!("{backup}:big.bin")]);
    assert_eq!(size, (64u64 << 20).to_string());
    assert_eq!(bytes(&repo, "big.bin"), b"small\n");
}

/// What `git <args>` prints, `input` on its stdin, trimmed.
fn git_stdin(repo: &Repo, args: &[&str], input: &str) -> String {
    let mut child = std::process::Command::new("git")
        .args(["-C", repo.path_str()])
        .args(args)
        .envs(common::GIT_ENV.iter().copied())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(child.stdin.as_mut().unwrap(), input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// Names a commit made elsewhere may hold that, written with the file system, would leave the
/// repository on Windows or land in `.git` on NTFS or HFS+: refused before the plan, the
/// confirmation and the backup, on every platform; nothing written.
#[test]
fn names_unsafe_on_some_system_are_refused() {
    let repo = Repo::new();
    repo.commit_file("f.txt", "one\n", "first");
    let blob = git_stdin(&repo, &["hash-object", "-w", "--stdin"], "evil\n");
    let mktree = |entries: String| git_stdin(&repo, &["mktree", "-z"], &entries);
    let inner = mktree(format!("100644 blob {blob}\tconfig\0"));
    let git_dirs = [
        ".git::$INDEX_ALLOCATION",
        ".g\u{200c}it",
        "\u{feff}.GIT",
        "GIT~1",
        ".git. ",
    ];
    let bad_names = [
        "..\\..\\AppData\\x.bat",
        "C:\\x.bat",
        "a\\b",
        "tab\there",
        "line\nbreak",
    ];
    let mut entries = String::new();
    for dir in git_dirs {
        entries.push_str(&format!("040000 tree {inner}\t{dir}\0"));
    }
    for name in bad_names {
        entries.push_str(&format!("100644 blob {blob}\t{name}\0"));
    }
    entries.push_str(&format!("100644 blob {blob}\ta:b\0"));
    let commit = repo.git(&["commit-tree", "-m", "evil", &mktree(entries)]);
    let config = bytes(&repo, ".git/config");
    let before = repo.git(&["status", "--porcelain", "--ignored", "-uall"]);
    let (r, mut s) = open(&repo);
    let cases = git_dirs
        .iter()
        .map(|d| (format!("{d}/config"), "engine-file-restore-git-dir"))
        .chain(
            bad_names
                .iter()
                .map(|n| (n.to_string(), "engine-file-restore-bad-name")),
        );
    for (path, key) in cases {
        for confirm in [false, true] {
            assert_eq!(
                invalid_key(r.run(
                    "file.restore",
                    &mut s,
                    json!({ "path": path, "rev": commit, "confirm": confirm })
                )),
                key,
                "{path:?}"
            );
        }
    }
    assert_eq!(bytes(&repo, ".git/config"), config);
    assert_eq!(backups(&repo), "");
    assert_eq!(
        repo.git(&["status", "--porcelain", "--ignored", "-uall"]),
        before
    );
    // On Windows `:` is refused too (a drive or a stream); elsewhere it is a name character.
    let colon = r.run(
        "file.restore",
        &mut s,
        json!({ "path": "a:b", "rev": commit, "confirm": true }),
    );
    if cfg!(windows) {
        assert_eq!(invalid_key(colon), "engine-file-restore-bad-name");
    } else {
        colon.unwrap();
        assert_eq!(bytes(&repo, "a:b"), b"evil\n");
    }
}

/// The file changes while the (slow) smudge filter runs: the check after the temporary file is
/// written, right before the rename, refuses; the edit is kept, the temporary file removed, the
/// error names the backup.
#[cfg(unix)]
#[test]
fn a_save_during_the_write_is_not_overwritten() {
    let repo = Repo::new();
    repo.commit_file(".gitattributes", "*.up filter=edit\n", "attributes");
    repo.write("f.up", "old\n");
    repo.stage(&["f.up"]);
    repo.commit("f");
    repo.git(&["rm", "--quiet", "--cached", "f.up"]);
    repo.commit("untrack");
    repo.write("f.up", "mine\n");
    // The filter runs in the worktree: it "saves" the file, then emits the content.
    repo.git(&[
        "config",
        "filter.edit.smudge",
        "printf 'saved\\n' >> f.up; cat",
    ]);
    let (r, mut s) = open(&repo);
    let err = restore(&r, &mut s, "f.up", "HEAD~1").unwrap_err();
    let text = err.to_string();
    let backup = backups(&repo);
    assert!(
        backup.starts_with("refs/project/backup/discard-"),
        "{backup}"
    );
    assert!(text.contains(&backup), "{text}");
    assert!(text.contains("changed"), "{text}");
    assert_eq!(repo.git(&["show", &format!("{backup}:f.up")]), "mine");
    assert_eq!(bytes(&repo, "f.up"), b"mine\nsaved\n");
    let names: Vec<String> = std::fs::read_dir(repo.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(!names.iter().any(|n| n.ends_with(".tmp")), "{names:?}");
}
