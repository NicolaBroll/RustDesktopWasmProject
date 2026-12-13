//! Tests of `repo.tree`, `file.show` and `file.restore` on the `MemoryBackend` sample repo
//! (with real git: `crates/git/tests/tree.rs`).

use super::{FileRestoreResult, RepoTreeResult};
use crate::test_util::{oid, same};
use crate::{
    EngineError, FileContent, GitIndex, GitRead, LocalState, MemoryBackend, MemoryOpener, Registry,
    Session,
};
use project_domain::{Change, Conflict, EntryKind, Operation, RepoPath, StatusEntry, UnmergedInfo};
use serde_json::{Value, json};
use std::sync::Arc;

fn open_with(repo: MemoryBackend) -> (Registry, Session) {
    let mut opener = MemoryOpener::new();
    opener.insert(MemoryOpener::SAMPLE_PATH, repo);
    let r = Registry::builtin();
    let mut s = Session::new(Arc::new(opener));
    r.run(
        "repo.open",
        &mut s,
        json!({ "path": MemoryOpener::SAMPLE_PATH }),
    )
    .unwrap();
    (r, s)
}

fn open() -> (Registry, Session) {
    open_with(MemoryBackend::sample())
}

fn run(r: &Registry, s: &mut Session, id: &str, params: Value) -> Value {
    r.run(id, s, params).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn names(out: &Value) -> Vec<String> {
    out["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap().to_owned())
        .collect()
}

fn status_of(s: &Session, path: &str) -> Option<StatusEntry> {
    let status = s.repo().unwrap().status().unwrap();
    status.entries.into_iter().find(|e| e.path == path.into())
}

#[test]
fn tree_of_the_root_and_of_a_folder() {
    let (r, mut s) = open();
    let out = run(&r, &mut s, "repo.tree", json!({ "rev": "HEAD" }));
    let typed: RepoTreeResult = same(out.clone());
    assert_eq!(typed.rev, oid(12));
    assert_eq!(out["path"], Value::Null);
    assert_eq!(
        names(&out),
        ["src", "tests", ".gitignore", "Cargo.toml", "README.md"]
    );
    let src = &out["entries"][0];
    assert_eq!(src["kind"], "dir");
    assert_eq!(src["mode"], 0o040000);
    assert!(src.get("size").is_none());
    let readme = &out["entries"][4];
    assert_eq!(readme["kind"], "file");
    assert_eq!(readme["path"], "README.md");
    assert!(readme["size"].as_u64().unwrap() > 0);

    let out = run(
        &r,
        &mut s,
        "repo.tree",
        json!({ "rev": "HEAD", "path": "src" }),
    );
    assert_eq!(out["path"], "src");
    assert_eq!(
        names(&out),
        [
            "bin",
            "graph.rs",
            "lib.rs",
            "log.rs",
            "panel.rs",
            "refs.rs",
            "status.rs"
        ]
    );
    assert_eq!(out["entries"][0]["path"], "src/bin");
    // An older commit: `.gitkeep` is there, `src` is not.
    let first = oid(1).to_string();
    let out = run(&r, &mut s, "repo.tree", json!({ "rev": first }));
    assert_eq!(names(&out), [".gitignore", ".gitkeep"]);
    assert_eq!(out["entries"][1]["size"], 0);
}

#[test]
fn tree_errors() {
    let (r, mut s) = open();
    for (params, key) in [
        (
            json!({ "rev": "HEAD", "path": "README.md" }),
            "engine-file-not-a-folder",
        ),
        (
            json!({ "rev": "HEAD", "path": "nope" }),
            "engine-file-missing-at",
        ),
        (
            json!({ "rev": "HEAD", "path": "src/../x" }),
            "engine-path-not-relative",
        ),
    ] {
        match r.run("repo.tree", &mut s, params.clone()) {
            Err(EngineError::InvalidParams { reason, .. }) => assert_eq!(reason.key(), key),
            other => panic!("{params}: {other:?}"),
        }
    }
    assert!(matches!(
        r.run("repo.tree", &mut s, json!({ "rev": "nope" })),
        Err(EngineError::UnknownRev(_))
    ));
    assert!(matches!(
        r.run("repo.tree", &mut s, json!({ "rev": "HEAD", "x": 1 })),
        Err(EngineError::InvalidParams { .. })
    ));
}

#[test]
fn show_text_truncated_and_errors() {
    let (r, mut s) = open();
    let out = run(
        &r,
        &mut s,
        "file.show",
        json!({ "rev": "HEAD", "path": "Cargo.toml" }),
    );
    let typed: FileContent = same(out.clone());
    assert!(!typed.binary && !typed.truncated && !typed.lossy && !typed.lfs_pointer);
    let text = typed.text.unwrap();
    assert!(text.starts_with("# Cargo.toml\n"), "{text}");
    assert_eq!(typed.size, text.len() as u64);
    assert_eq!(out["rev"], oid(12).to_string());

    let out = run(
        &r,
        &mut s,
        "file.show",
        json!({ "rev": "HEAD", "path": "Cargo.toml", "max_bytes": 5 }),
    );
    assert_eq!(out["truncated"], true);
    assert_eq!(out["text"], "# Car");
    assert!(out["size"].as_u64().unwrap() > 5);

    for (params, key) in [
        (
            json!({ "rev": "HEAD", "path": "src" }),
            "engine-file-not-a-file",
        ),
        (
            json!({ "rev": "HEAD", "path": "note.txt" }),
            "engine-file-missing-at",
        ),
        (
            json!({ "rev": "HEAD", "path": "Cargo.toml", "max_bytes": 16_777_217 }),
            "engine-file-show-too-large",
        ),
    ] {
        match r.run("file.show", &mut s, params.clone()) {
            Err(EngineError::InvalidParams { reason, .. }) => assert_eq!(reason.key(), key),
            other => panic!("{params}: {other:?}"),
        }
    }
    // The largest allowed is accepted.
    run(
        &r,
        &mut s,
        "file.show",
        json!({ "rev": "HEAD", "path": "Cargo.toml", "max_bytes": 16_777_216 }),
    );
}

#[test]
fn restore_needs_confirm_and_backs_up_local_changes() {
    let (r, mut s) = open();
    let head_lib = run(
        &r,
        &mut s,
        "file.show",
        json!({ "rev": "HEAD", "path": "src/lib.rs" }),
    );
    let err = r
        .run(
            "file.restore",
            &mut s,
            json!({ "path": "src/lib.rs", "rev": "HEAD" }),
        )
        .unwrap_err();
    match &err {
        EngineError::ConfirmRequired {
            command, reason, ..
        } => {
            assert_eq!(*command, "file.restore");
            assert_eq!(reason.key(), "engine-file-restore-confirm");
            assert!(reason.to_string().contains("backup"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    assert!(status_of(&s, "src/lib.rs").is_some());

    let out = run(
        &r,
        &mut s,
        "file.restore",
        json!({ "path": "src/lib.rs", "rev": "HEAD", "confirm": true }),
    );
    let typed: FileRestoreResult = same(out.clone());
    assert_eq!(typed.local, LocalState::Modified);
    let backup = typed.backup.unwrap();
    assert_eq!(backup, "refs/project/backup/discard-1");
    // Worktree equal to HEAD and the index: no more entry.
    assert!(status_of(&s, "src/lib.rs").is_none());
    assert!(out["status"].is_object());
    assert!(out.get("can_undo").is_none());
    let now = run(&r, &mut s, "repo.status", json!({}));
    assert!(!now.to_string().contains("src/lib.rs"));
    assert!(head_lib["size"].as_u64().unwrap() > 0);
    // Nothing in the journal.
    let history = run(&r, &mut s, "edit.history", json!({}));
    assert_eq!(history["done"], json!([]));
}

#[test]
fn restore_staged_file_keeps_the_index() {
    let (r, mut s) = open();
    let out = run(
        &r,
        &mut s,
        "file.restore",
        json!({ "path": "README.md", "rev": "HEAD", "confirm": true }),
    );
    assert_eq!(out["local"], "modified");
    let entry = status_of(&s, "README.md").unwrap();
    // The staged change stays; the worktree now differs from the index (it is HEAD's).
    assert_eq!(entry.index, Change::Modified);
    assert_eq!(entry.worktree, Change::Modified);
}

#[test]
fn restore_of_a_deleted_file_and_of_a_clean_file() {
    let (r, mut s) = open();
    let first = oid(1).to_string();
    let err = r
        .run(
            "file.restore",
            &mut s,
            json!({ "path": ".gitkeep", "rev": first }),
        )
        .unwrap_err();
    match &err {
        EngineError::ConfirmRequired { reason, .. } => {
            assert!(!reason.to_string().contains("backup"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    let out = run(
        &r,
        &mut s,
        "file.restore",
        json!({ "path": ".gitkeep", "rev": first, "confirm": true }),
    );
    assert_eq!(out["local"], "absent");
    assert_eq!(out["backup"], Value::Null);
    assert!(matches!(
        status_of(&s, ".gitkeep").unwrap().kind,
        EntryKind::Untracked
    ));

    let third = oid(3).to_string();
    let out = run(
        &r,
        &mut s,
        "file.restore",
        json!({ "path": "Cargo.toml", "rev": third, "confirm": true }),
    );
    assert_eq!(out["local"], "clean");
    assert_eq!(out["backup"], Value::Null);
    assert_eq!(
        status_of(&s, "Cargo.toml").unwrap().worktree,
        Change::Modified
    );
}

#[test]
fn restore_over_an_untracked_file_backs_it_up() {
    let mut repo = MemoryBackend::sample();
    repo.add_untracked(".gitkeep", "mine\n");
    let (r, mut s) = open_with(repo);
    let out = run(
        &r,
        &mut s,
        "file.restore",
        json!({ "path": ".gitkeep", "rev": oid(1).to_string(), "confirm": true }),
    );
    assert_eq!(out["local"], "untracked");
    assert_eq!(out["backup"], "refs/project/backup/discard-1");
}

#[test]
fn restore_refusals_change_nothing() {
    let mut repo = MemoryBackend::sample();
    let mut entries = repo.status().unwrap().entries;
    entries.push(StatusEntry {
        path: RepoPath::from("src/log.rs"),
        index: Change::Unmerged,
        worktree: Change::Unmerged,
        kind: EntryKind::Unmerged(UnmergedInfo {
            conflict: Conflict::BothModified,
            submodule: None,
            mode_base: 0o100644,
            mode_ours: 0o100644,
            mode_theirs: 0o100644,
            mode_worktree: 0o100644,
            oid_base: oid(0),
            oid_ours: oid(1_001),
            oid_theirs: oid(1_002),
        }),
    });
    repo.set_entries(entries);
    let (r, mut s) = open_with(repo);
    let before = s.repo().unwrap().status().unwrap();
    for (params, key) in [
        (
            json!({ "path": "note.txt", "rev": "HEAD" }),
            "engine-file-missing-at",
        ),
        (
            json!({ "path": "src", "rev": "HEAD" }),
            "engine-file-not-a-file",
        ),
        (
            json!({ "path": "../x", "rev": "HEAD" }),
            "engine-path-not-relative",
        ),
    ] {
        let params = {
            let mut p = params;
            p["confirm"] = json!(true);
            p
        };
        match r.run("file.restore", &mut s, params.clone()) {
            Err(EngineError::InvalidParams { reason, .. }) => assert_eq!(reason.key(), key),
            other => panic!("{params}: {other:?}"),
        }
    }
    match r.run(
        "file.restore",
        &mut s,
        json!({ "path": "src/log.rs", "rev": "HEAD", "confirm": true }),
    ) {
        Err(EngineError::NotAllowed(m)) => assert_eq!(m.key(), "engine-file-restore-unmerged"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        r.run(
            "file.restore",
            &mut s,
            json!({ "path": "a", "rev": "nope", "confirm": true })
        ),
        Err(EngineError::UnknownRev(_))
    ));
    assert!(matches!(
        r.run(
            "file.restore",
            &mut s,
            json!({ "path": "a", "rev": "HEAD", "confirm": "yes" })
        ),
        Err(EngineError::InvalidParams { .. })
    ));
    assert_eq!(s.repo().unwrap().status().unwrap(), before);
}

#[test]
fn restore_refused_during_an_operation() {
    let mut repo = MemoryBackend::sample();
    repo.set_operation(Some(Operation::Merge));
    let (r, mut s) = open_with(repo);
    match r.run(
        "file.restore",
        &mut s,
        json!({ "path": "src/lib.rs", "rev": "HEAD", "confirm": true }),
    ) {
        Err(EngineError::NotAllowed(m)) => assert_eq!(m.key(), "engine-operation-in-progress"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn restore_backup_failure_writes_nothing() {
    let mut repo = MemoryBackend::sample();
    repo.fail_line_backups("cannot lock ref");
    let (r, mut s) = open_with(repo);
    let before = s.repo().unwrap().status().unwrap();
    let err = r
        .run(
            "file.restore",
            &mut s,
            json!({ "path": "src/lib.rs", "rev": "HEAD", "confirm": true }),
        )
        .unwrap_err();
    assert!(err.to_string().contains("cannot lock ref"), "{err}");
    assert_eq!(s.repo().unwrap().status().unwrap(), before);
}

#[test]
fn restore_refuses_a_plan_that_changed() {
    let mut repo = MemoryBackend::sample();
    let first = oid(1);
    let plan = repo.restore_file_plan(&".gitkeep".into(), &first).unwrap();
    assert_eq!(plan.local, LocalState::Absent);
    repo.add_untracked(".gitkeep", "appeared\n");
    match repo.restore_file(&plan) {
        Err(EngineError::NotAllowed(m)) => assert_eq!(m.key(), "engine-file-restore-changed"),
        other => panic!("{other:?}"),
    }
    assert!(repo.line_backups().is_empty());
}

#[test]
fn the_backup_holds_the_old_bytes() {
    let mut repo = MemoryBackend::sample();
    let path = RepoPath::from("src/lib.rs");
    let plan = repo.restore_file_plan(&path, &oid(12)).unwrap();
    let old = repo.status().unwrap();
    assert!(old.entries.iter().any(|e| e.path == path));
    let out = repo.restore_file(&plan).unwrap();
    let (name, saved_path, blob) = repo.line_backups()[0].clone();
    assert_eq!(Some(name), out.backup);
    assert_eq!(saved_path, path);
    let bytes = repo.blob_head(&blob, u64::MAX).unwrap();
    assert!(
        String::from_utf8(bytes)
            .unwrap()
            .contains("unstaged change")
    );
}

/// A commit `other` (child of HEAD) where `docs` is a file.
fn with_docs_file(repo: &mut MemoryBackend) -> project_domain::Oid {
    use project_domain::{ChangedFile, Commit, Signature};
    let id = oid(99);
    let blob = oid(9_900);
    repo.set_blob(blob, "docs as a file\n");
    let sig = Signature {
        name: "Ada".into(),
        email: "ada@example.com".into(),
        time: 1_800_000_000,
        offset_min: 0,
    };
    repo.insert_commit(Commit {
        id,
        parents: vec![oid(12)],
        author: sig.clone(),
        committer: sig,
        summary: "docs file".into(),
        body: String::new(),
    });
    repo.set_changes(
        id,
        vec![ChangedFile {
            path: "docs".into(),
            change: Change::Added,
            original: None,
            score: None,
            old_mode: 0,
            new_mode: 0o100644,
            old_oid: oid(0),
            new_oid: blob,
        }],
    );
    id
}

/// As on the `CliBackend`, only files on disk under the path are in the way: index entries
/// whose files are gone are not.
#[test]
fn a_folder_is_in_the_way_only_with_files_on_disk() {
    let mut repo = MemoryBackend::sample();
    let other = with_docs_file(&mut repo);
    // `docs/guide.md` is staged and on disk.
    match repo.restore_file_plan(&"docs".into(), &other) {
        Err(EngineError::NotAllowed(m)) => assert_eq!(m.key(), "engine-discard-in-the-way-git"),
        other => panic!("{other:?}"),
    }
    // Deleted from the worktree, still in the index.
    let mut entries = repo.status().unwrap().entries;
    for e in &mut entries {
        if e.path == "docs/guide.md".into() {
            e.worktree = Change::Deleted;
        }
    }
    repo.set_entries(entries);
    let plan = repo.restore_file_plan(&"docs".into(), &other).unwrap();
    assert_eq!(plan.local, LocalState::Absent);
}

#[test]
fn restore_refuses_paths_inside_git_folders() {
    let (r, mut s) = open();
    let cases = [
        (".git/config", "engine-file-restore-git-dir"),
        ("sub/.GIT/hooks/pre-commit", "engine-file-restore-git-dir"),
        (".git./x", "engine-file-restore-git-dir"),
        (
            ".git::$INDEX_ALLOCATION/config",
            "engine-file-restore-git-dir",
        ),
        (".g\u{200c}it/config", "engine-file-restore-git-dir"),
        ("GIT~1/config", "engine-file-restore-git-dir"),
        ("..\\..\\x.bat", "engine-file-restore-bad-name"),
        ("docs\\a.md", "engine-file-restore-bad-name"),
        ("bell\u{7}", "engine-file-restore-bad-name"),
    ];
    for (path, key) in cases {
        for confirm in [false, true] {
            match r.run(
                "file.restore",
                &mut s,
                json!({ "path": path, "rev": "HEAD", "confirm": confirm }),
            ) {
                Err(EngineError::InvalidParams { reason, .. }) => {
                    assert_eq!(reason.key(), key, "{path:?}");
                }
                other => panic!("{path:?}: {other:?}"),
            }
        }
    }
}
