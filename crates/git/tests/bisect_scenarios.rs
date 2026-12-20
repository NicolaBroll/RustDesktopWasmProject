//! Edge-case scenarios of `bisect.*` (S70) with the `CliBackend` on temporary repos, beyond
//! `bisect.rs`: the user's `core.hooksPath` and `submodule.recurse=true` with a submodule that
//! moves between commits, a sparse checkout (cone mode), a start branch whose name is not UTF-8
//! and one deleted from the terminal during the bisect, `git bisect replay` of the log the app
//! wrote, a terminal mark between the app's read and its mark, a `BISECT_HEAD` left behind by a
//! crash, a large history with merges, and `core.autocrlf`.
//!
//! The setup uses only what git 2.30 has (`sparse-checkout init --cone`/`set`, `fast-import`,
//! `bisect replay`, `submodule add`); the protocol of a local submodule is allowed with `-c`.

mod common;

use common::{GIT_ENV, Repo};
use project_domain::Oid;
use project_engine::{EngineError, Registry, Session};
use serde_json::{Value, json};
use std::path::Path;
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

fn err(r: &Registry, s: &mut Session, id: &str, params: Value) -> EngineError {
    r.run(id, s, params).unwrap_err()
}

fn status(r: &Registry, s: &mut Session) -> Value {
    run(r, s, "bisect.status", json!({}))
}

fn start(r: &Registry, s: &mut Session, good: Oid) -> Value {
    run(r, s, "bisect.start", json!({ "good": [good.to_string()] }))
}

/// Commits `c1`..`cn` in a line, each writing `f.txt` = `n`; the ids in order.
fn linear(repo: &Repo, n: usize) -> Vec<Oid> {
    (1..=n)
        .map(|i| repo.commit_file("f.txt", &format!("{i}\n"), &format!("c{i}")))
        .collect()
}

fn subject(repo: &Repo, id: &Value) -> String {
    repo.git(&["log", "-1", "--format=%s", id.as_str().unwrap()])
}

fn number(repo: &Repo, id: &Value) -> usize {
    subject(repo, id)[1..].parse().unwrap()
}

/// What git keeps of the bisect: refs, log, HEAD (symbolic or not).
fn git_state(repo: &Repo) -> (String, String, String) {
    (
        repo.git(&["for-each-ref", "refs/bisect/"]),
        std::fs::read_to_string(repo.path().join(".git/BISECT_LOG")).unwrap_or_default(),
        std::fs::read_to_string(repo.path().join(".git/HEAD")).unwrap(),
    )
}

fn head(repo: &Repo) -> String {
    repo.git(&["rev-parse", "HEAD"])
}

/// Marks the current commit until the first bad one is found (`check` runs at every step,
/// before the mark); the first bad commit and the number of steps.
fn walk(
    repo: &Repo,
    r: &Registry,
    s: &mut Session,
    is_bad: impl Fn(&Value) -> bool,
    check: impl Fn(&Value),
) -> (Value, usize) {
    for steps in 0..40 {
        let state = status(r, s);
        if !state["first_bad"].is_null() {
            return (state["first_bad"].clone(), steps);
        }
        let current = state["current"].clone();
        assert_eq!(head(repo), current.as_str().unwrap());
        check(&current);
        let mark = if is_bad(&current) { "bad" } else { "good" };
        let out = run(r, s, "bisect.mark", json!({ "mark": mark }));
        assert_eq!(out["marked"], current);
    }
    panic!("the bisect did not end");
}

#[cfg(unix)]
fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

// ---------------------------------------------------------------------------------------------
// Scenarios

/// Eight commits `c1`..`c8` on `main` and `core.hooksPath` set to `.git/my-hooks`, whose
/// `post-checkout` appends its arguments to `.git/hook.log`. The default `.git/hooks` has a
/// `post-checkout` that fails, so a run of the wrong one shows.
#[cfg(unix)]
fn repo_with_hooks_path() -> (Repo, Vec<Oid>) {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    let hooks = repo.path().join(".git/my-hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let log = repo.path().join(".git/hook.log");
    let hook = hooks.join("post-checkout");
    std::fs::write(
        &hook,
        format!("#!/bin/sh\necho \"$1 $2 $3\" >> '{}'\n", log.display()),
    )
    .unwrap();
    make_executable(&hook);
    let wrong = repo.path().join(".git/hooks/post-checkout");
    std::fs::write(&wrong, "#!/bin/sh\necho wrong hook >&2\nexit 1\n").unwrap();
    make_executable(&wrong);
    repo.git(&["config", "core.hooksPath", hooks.to_str().unwrap()]);
    (repo, ids)
}

#[cfg(unix)]
#[test]
fn the_hooks_of_core_hooks_path_run_at_every_step_and_at_the_reset() {
    let (repo, ids) = repo_with_hooks_path();
    let log = repo.path().join(".git/hook.log");
    let (r, mut s) = open(&repo);
    let out = start(&r, &mut s, ids[0]);
    assert!(!out["warnings"].to_string().contains("wrong hook"), "{out}");
    let (first_bad, steps) = walk(&repo, &r, &mut s, |id| number(&repo, id) >= 6, |_| {});
    assert_eq!(subject(&repo, &first_bad), "c6");
    let out = run(&r, &mut s, "bisect.reset", json!({}));
    assert!(!out["warnings"].to_string().contains("wrong hook"), "{out}");
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main");

    // One run per checkout (the start, each step that moved HEAD, the reset), with git's
    // arguments: old HEAD, new HEAD, 1 (a branch checkout).
    let lines: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert!(lines.len() >= steps, "{lines:?}");
    let last = lines.last().unwrap();
    assert!(
        last.ends_with(&format!("{} 1", ids[7])),
        "the reset's checkout ends on main: {lines:?}"
    );
    assert!(lines.iter().all(|l| l.ends_with(" 1")), "{lines:?}");
}

/// A superproject with `submodule.recurse=true` whose submodule `sub` (from a local library)
/// moves at every commit: `c1`..`c6`, commit `cN` records the library's `lN` and writes
/// `f.txt` = `N`. The submodule is checked out at `l6`.
fn repo_with_moving_submodule() -> (Repo, Repo, Vec<Oid>, Vec<Oid>) {
    let library = Repo::new();
    let lib: Vec<Oid> = (1..=6)
        .map(|i| library.commit_file("lib.txt", &format!("lib {i}\n"), &format!("l{i}")))
        .collect();
    let repo = Repo::new();
    repo.commit_file("f.txt", "0\n", "c0");
    repo.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "--quiet",
        "add",
        library.path_str(),
        "sub",
    ]);
    let sub = repo.path().join("sub");
    let mut ids = Vec::new();
    for (i, l) in lib.iter().enumerate() {
        git_in(&sub, &["checkout", "--quiet", "--detach", &l.to_string()]);
        repo.write("f.txt", &format!("{}\n", i + 1));
        repo.stage(&["f.txt", "sub"]);
        ids.push(repo.commit(&format!("c{}", i + 1)));
    }
    repo.git(&["config", "submodule.recurse", "true"]);
    (repo, library, ids, lib)
}

/// Git in `dir`, with the tests' environment; stdout.
fn git_in(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .envs(GIT_ENV.iter().copied())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
}

#[test]
fn with_submodule_recurse_the_steps_leave_the_submodule_alone_and_go_on() {
    let (repo, _library, ids, lib) = repo_with_moving_submodule();
    let sub = repo.path().join("sub");
    let (r, mut s) = open(&repo);
    start(&r, &mut s, ids[0]);
    // Every git run of the app has `-c submodule.recurse=false` (`submodules.md`), as
    // `commit.checkout`: the submodule stays on `l6`, the superproject shows its commit as
    // changed, and that does not block the next step.
    let check = |current: &Value| {
        let n = number(&repo, current);
        assert_eq!(git_in(&sub, &["rev-parse", "HEAD"]), lib[5].to_string());
        assert_eq!(repo.git(&["rev-parse", "HEAD:sub"]), lib[n - 1].to_string());
        assert_eq!(
            std::fs::read_to_string(repo.path().join("f.txt")).unwrap(),
            format!("{n}\n")
        );
        let changed = repo.git(&["status", "--porcelain"]);
        assert_eq!(changed, if n == 6 { "" } else { " M sub" }, "c{n}");
    };
    let (first_bad, _) = walk(&repo, &r, &mut s, |id| number(&repo, id) >= 4, check);
    assert_eq!(subject(&repo, &first_bad), "c4");
    run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main");
    assert_eq!(git_in(&sub, &["rev-parse", "HEAD"]), lib[5].to_string());
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

/// Commits `c1`..`c8`, each changing `in/f.txt` and `out/f.txt`, in a sparse checkout (cone
/// mode) of `in` only.
fn repo_with_sparse_checkout() -> (Repo, Vec<Oid>) {
    let repo = Repo::new();
    repo.commit_file("top.txt", "top\n", "c0");
    let ids = (1..=8)
        .map(|i| {
            repo.write("in/f.txt", &format!("{i}\n"));
            repo.write("out/f.txt", &format!("{i}\n"));
            repo.stage(&["in/f.txt", "out/f.txt"]);
            repo.commit(&format!("c{i}"))
        })
        .collect();
    repo.git(&["sparse-checkout", "init", "--cone"]);
    repo.git(&["sparse-checkout", "set", "in"]);
    assert!(!repo.path().join("out").exists());
    (repo, ids)
}

#[test]
fn a_sparse_checkout_stays_sparse_at_every_step() {
    let (repo, ids) = repo_with_sparse_checkout();
    let (r, mut s) = open(&repo);
    start(&r, &mut s, ids[0]);
    let check = |current: &Value| {
        let n = number(&repo, current);
        assert_eq!(
            std::fs::read_to_string(repo.path().join("in/f.txt")).unwrap(),
            format!("{n}\n")
        );
        assert!(!repo.path().join("out").exists(), "out came back at c{n}");
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    };
    let (first_bad, _) = walk(&repo, &r, &mut s, |id| number(&repo, id) >= 3, check);
    assert_eq!(subject(&repo, &first_bad), "c3");
    run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main");
    assert!(!repo.path().join("out").exists());
    assert_eq!(repo.git(&["sparse-checkout", "list"]), "in");
}

/// Eight commits on `main`, then HEAD on the branch `topic-\xff` (not UTF-8) at `c8`, and a
/// decoy branch `topic-\u{fffd}` (what a lossy reading of that name gives) at `c2`.
#[cfg(unix)]
fn repo_with_non_utf8_branch() -> (Repo, Vec<Oid>) {
    use std::os::unix::ffi::OsStrExt;
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    let heads = repo.path().join(".git/refs/heads");
    std::fs::write(
        heads.join(std::ffi::OsStr::from_bytes(b"topic-\xff")),
        format!("{}\n", ids[7]),
    )
    .unwrap();
    repo.git(&["branch", "topic-\u{fffd}", &ids[1].to_string()]);
    std::fs::write(
        repo.path().join(".git/HEAD"),
        b"ref: refs/heads/topic-\xff\n",
    )
    .unwrap();
    assert_eq!(head(&repo), ids[7].to_string());
    (repo, ids)
}

#[cfg(unix)]
#[test]
// A lossy reading of `BISECT_START` (`\xff` as U+FFFD) would take the existing branch
// `topic-\u{fffd}` as the start and switch to it: the bytes kept (back to `topic-\xff`) or a
// refusal, nothing changed.
fn a_start_branch_with_a_non_utf8_name_is_restored_or_refused_never_swapped() {
    let (repo, ids) = repo_with_non_utf8_branch();
    let (r, mut s) = open(&repo);
    let out = r.run(
        "bisect.start",
        &mut s,
        json!({ "good": [ids[0].to_string()] }),
    );
    let Ok(out) = out else {
        // A clear refusal before anything changed is acceptable too.
        assert_eq!(
            std::fs::read(repo.path().join(".git/HEAD")).unwrap(),
            b"ref: refs/heads/topic-\xff\n"
        );
        assert!(!repo.path().join(".git/BISECT_START").exists());
        return;
    };
    assert_eq!(
        std::fs::read(repo.path().join(".git/BISECT_START")).unwrap(),
        b"topic-\xff\n",
        "git keeps the raw name"
    );
    assert_ne!(subject(&repo, &out["bisect"]["current"]), "c8");
    let before = git_state(&repo);
    match r.run("bisect.reset", &mut s, json!({})) {
        Ok(_) => assert_eq!(
            std::fs::read(repo.path().join(".git/HEAD")).unwrap(),
            b"ref: refs/heads/topic-\xff\n",
            "the reset went back to another branch"
        ),
        Err(e) => {
            // Refused: nothing changed, and the decoy is not touched.
            assert!(matches!(e, EngineError::NotAllowed(_)), "{e}");
            assert_eq!(git_state(&repo), before);
        }
    }
    assert_eq!(
        repo.git(&["rev-parse", "topic-\u{fffd}"]),
        ids[1].to_string()
    );
}

/// Eight commits on `main`, then the branch `feature` with `f1`, `f2` on top, checked out.
fn repo_with_feature_branch() -> (Repo, Vec<Oid>) {
    let repo = Repo::new();
    let mut ids = linear(&repo, 8);
    repo.branch("feature");
    repo.checkout("feature");
    ids.push(repo.commit_file("f.txt", "f1\n", "f1"));
    ids.push(repo.commit_file("f.txt", "f2\n", "f2"));
    (repo, ids)
}

#[test]
fn a_start_branch_deleted_from_the_terminal_refuses_the_reset_and_loses_nothing() {
    let (repo, ids) = repo_with_feature_branch();
    let (r, mut s) = open(&repo);
    start(&r, &mut s, ids[0]);
    // `update-ref -d`: newer git refuses `branch -D` of the branch being bisected.
    repo.git(&["update-ref", "-d", "refs/heads/feature"]);
    let shown = status(&r, &mut s);
    assert_eq!(shown["start"], json!({ "branch": "refs/heads/feature" }));
    let before = git_state(&repo);
    let e = err(&r, &mut s, "bisect.reset", json!({}));
    assert!(matches!(e, EngineError::NotAllowed(_)), "{e}");
    let text = e.to_string();
    assert!(text.contains("feature"), "{text}");
    // Nothing changed: the bisect goes on, the tip of the deleted branch is kept by the bisect.
    assert_eq!(git_state(&repo), before);
    assert_eq!(status(&r, &mut s), shown);
    assert_eq!(
        repo.git(&["rev-parse", "refs/bisect/bad"]),
        ids[9].to_string()
    );

    // The branch back: the reset goes on.
    repo.git(&["branch", "feature", &ids[9].to_string()]);
    run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/feature");
    assert_eq!(status(&r, &mut s), Value::Null);
}

#[test]
fn the_log_the_app_wrote_replays_in_the_terminal_to_the_same_state() {
    let repo = Repo::new();
    let ids = linear(&repo, 16);
    let (r, mut s) = open(&repo);
    start(&r, &mut s, ids[0]);
    run(&r, &mut s, "bisect.mark", json!({ "mark": "good" }));
    run(&r, &mut s, "bisect.mark", json!({ "mark": "skip" }));
    run(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
    let shown = status(&r, &mut s);
    let refs = repo.git(&["for-each-ref", "refs/bisect/"]);
    let log = repo.git(&["bisect", "log"]);
    let saved = repo.path().join(".git/saved-bisect.log");
    std::fs::write(&saved, format!("{log}\n")).unwrap();
    run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(status(&r, &mut s), Value::Null);

    repo.git(&["bisect", "replay", saved.to_str().unwrap()]);
    assert_eq!(repo.git(&["for-each-ref", "refs/bisect/"]), refs);
    assert_eq!(status(&r, &mut s), shown);
    // And the app goes on from the replayed bisect.
    let (first_bad, _) = walk(&repo, &r, &mut s, |id| number(&repo, id) >= 4, |_| {});
    assert!(number(&repo, &first_bad) >= 2, "{first_bad}");
    run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main");
}

#[test]
fn a_terminal_mark_between_the_read_and_the_mark_is_never_mixed_up() {
    let repo = Repo::new();
    let ids = linear(&repo, 16);
    let (r, mut s) = open(&repo);
    start(&r, &mut s, ids[0]);
    // The UI showed `shown` as the commit to test; the terminal marks it good meanwhile.
    let shown = status(&r, &mut s)["current"].clone();
    repo.git(&["bisect", "good"]);
    let after_terminal = git_state(&repo);
    let next = head(&repo);
    assert_ne!(next, shown.as_str().unwrap());

    // The app's mark of the commit it showed, as bad: git refuses (good and bad), the
    // terminal's state is left as it is.
    let e = err(
        &r,
        &mut s,
        "bisect.mark",
        json!({ "mark": "bad", "rev": &shown }),
    );
    assert!(
        matches!(
            e,
            EngineError::Git { .. } | EngineError::GitWithReason { .. }
        ),
        "{e}"
    );
    assert_eq!(git_state(&repo), after_terminal);
    assert!(!repo.path().join(".git/BISECT_HEAD").exists());

    // The same mark as the terminal's: consistent, the bisect stays where the terminal left it.
    let out = run(
        &r,
        &mut s,
        "bisect.mark",
        json!({ "mark": "good", "rev": &shown }),
    );
    assert_eq!(out["marked"], shown);
    assert_eq!(out["bisect"]["current"], next.as_str());
    assert_eq!(head(&repo), next);

    // Without `rev`, the mark goes to the commit to test now (HEAD), not the one shown.
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
    assert_eq!(out["marked"], next.as_str());
    assert_eq!(repo.git(&["rev-parse", "refs/bisect/bad"]), next);
    assert!(!repo.path().join(".git/BISECT_HEAD").exists());
}

/// A bisect started in the app on `c1`..`c8` and a `BISECT_HEAD` left behind as if the app
/// died during a step: git already wrote the next commit to test into it, HEAD did not move.
fn repo_with_leftover_bisect_head() -> (Repo, Vec<Oid>, Oid) {
    let repo = Repo::new();
    let ids = linear(&repo, 8);
    let (r, mut s) = open(&repo);
    start(&r, &mut s, ids[0]);
    let tested: Oid = head(&repo).parse().unwrap();
    // The step as the app runs it: `BISECT_HEAD` at HEAD, then `git bisect good`.
    repo.git(&["update-ref", "--no-deref", "BISECT_HEAD", "HEAD"]);
    repo.git(&["bisect", "good", &tested.to_string()]);
    assert_eq!(head(&repo), tested.to_string());
    (repo, ids, tested)
}

#[test]
// A `BISECT_HEAD` the app left behind is not git's `--no-checkout` mode (`BISECT_LOG` has no
// `'--no-checkout'` in the start line): the reset checks out the start, as in any bisect the
// app started.
fn a_bisect_head_left_by_a_crash_is_read_and_the_reset_goes_back_to_the_branch() {
    let (repo, ids, tested) = repo_with_leftover_bisect_head();
    let next = repo.rev("BISECT_HEAD");
    assert_ne!(next, tested);
    let (r, mut s) = open(&repo);
    // Readable: the commit to test is the one git chose.
    let state = status(&r, &mut s);
    assert_eq!(state["current"], next.to_string());
    assert_eq!(state["good"].as_array().unwrap().len(), 2);
    // The bisect was not started with `--no-checkout`: the reset should still bring the user
    // back to `main`, as after any bisect the app started.
    let out = run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(out["head"], json!({ "branch": "refs/heads/main" }));
    assert_eq!(
        std::fs::read_to_string(repo.path().join(".git/HEAD")).unwrap(),
        "ref: refs/heads/main\n",
        "the reset reports main but HEAD stays detached at {tested}"
    );
    assert_eq!(head(&repo), ids[7].to_string());
    assert!(!repo.path().join(".git/BISECT_HEAD").exists());
}

#[test]
// The same leftover seen by `bisect.mark` without `rev`: the commit git chose is checked out
// (not marked, it was never tested), not only `BISECT_HEAD` moved.
fn a_bisect_head_left_by_a_crash_does_not_leave_the_next_step_unchecked_out() {
    let (repo, _ids, _tested) = repo_with_leftover_bisect_head();
    let (r, mut s) = open(&repo);
    let shown = status(&r, &mut s)["current"].clone();
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
    assert_eq!(out["marked"], Value::Null);
    assert_eq!(out["bisect"]["current"], shown);
    // After it the worktree is on the commit to test, as after every step.
    let current = out["bisect"]["current"].as_str().unwrap().to_owned();
    assert_eq!(
        head(&repo),
        current,
        "HEAD was not moved to the commit to test"
    );
    assert!(!repo.path().join(".git/BISECT_HEAD").exists());
}

#[test]
fn a_bisect_head_left_by_a_crash_is_put_back_when_a_step_is_refused() {
    let (repo, _ids, _tested) = repo_with_leftover_bisect_head();
    let (r, mut s) = open(&repo);
    let shown = status(&r, &mut s);
    let leftover = repo.rev("BISECT_HEAD");
    // A local change the next checkout would overwrite: the step is refused, nothing changed,
    // `BISECT_HEAD` included.
    std::fs::write(repo.path().join("f.txt"), "local\n").unwrap();
    let before = git_state(&repo);
    let e = err(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
    assert!(matches!(e, EngineError::CheckoutConflict { .. }), "{e}");
    assert_eq!(git_state(&repo), before);
    assert_eq!(repo.rev("BISECT_HEAD"), leftover);
    assert_eq!(status(&r, &mut s), shown);
    // Without the change the same mark goes on and checks the next commit out.
    std::fs::remove_file(repo.path().join("f.txt")).unwrap();
    repo.git(&["checkout", "--", "f.txt"]);
    let out = run(&r, &mut s, "bisect.mark", json!({ "mark": "bad" }));
    assert_eq!(head(&repo), out["bisect"]["current"].as_str().unwrap());
    assert!(!repo.path().join(".git/BISECT_HEAD").exists());
}

/// Commits made with `git fast-import`: `m1`..`m<n>` in a line on `main`, writing `f.txt` = the
/// number, and every 400 commits a branch of 3 commits from 50 commits earlier merged back
/// (`merge <i>`). The ids of the main line, `m1` first.
fn repo_with_large_history(n: usize) -> (Repo, Vec<Oid>) {
    let repo = Repo::new();
    let mut stream = String::new();
    let mut mark = 0usize;
    let mut time = 1_700_000_000u64;
    let mut main_marks = Vec::new();
    let mut commit = |stream: &mut String, msg: &str, from: Option<usize>, merge: Option<usize>| {
        mark += 1;
        time += 60;
        let data = format!("{msg}\n");
        stream.push_str(&format!(
            "commit refs/heads/main\nmark :{mark}\nauthor Ada <ada@example.com> {time} +0200\n\
             committer Bob <bob@example.com> {time} +0200\ndata {}\n{msg}\n",
            msg.len()
        ));
        if let Some(from) = from {
            stream.push_str(&format!("from :{from}\n"));
        }
        if let Some(merge) = merge {
            stream.push_str(&format!("merge :{merge}\n"));
        }
        stream.push_str(&format!(
            "M 100644 inline f.txt\ndata {}\n{data}\n",
            data.len()
        ));
        mark
    };
    let mut prev = None;
    for i in 1..=n {
        let m = if i % 400 == 0 {
            let base = main_marks[i - 51];
            let mut side = base;
            for k in 1..=3 {
                side = commit(&mut stream, &format!("side {i}.{k}"), Some(side), None);
            }
            commit(&mut stream, &format!("m{i}"), prev, Some(side))
        } else {
            commit(&mut stream, &format!("m{i}"), prev, None)
        };
        main_marks.push(m);
        prev = Some(m);
    }
    let marks_file = repo.path().join(".git/marks");
    let mut child = std::process::Command::new("git")
        .arg("-C")
        .arg(repo.path())
        .args(["fast-import", "--quiet"])
        .arg(format!("--export-marks={}", marks_file.display()))
        .envs(GIT_ENV.iter().copied())
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stream.as_bytes())
            .unwrap();
    }
    assert!(child.wait().unwrap().success());
    let marks: std::collections::HashMap<usize, Oid> = std::fs::read_to_string(&marks_file)
        .unwrap()
        .lines()
        .map(|l| {
            let (m, id) = l.split_once(' ').unwrap();
            (m[1..].parse().unwrap(), id.parse().unwrap())
        })
        .collect();
    std::fs::remove_file(&marks_file).unwrap();
    repo.git(&["reset", "--quiet", "--hard", "main"]);
    (repo, main_marks.iter().map(|m| marks[m]).collect())
}

#[test]
fn a_large_history_with_merges_is_bisected_to_the_first_bad_commit_quickly() {
    let t0 = std::time::Instant::now();
    let (repo, ids) = repo_with_large_history(2000);
    let bad = ids[1336];
    let (r, mut s) = open(&repo);
    let out = start(&r, &mut s, ids[0]);
    assert!(out["bisect"]["steps"].as_u64().unwrap() >= 10, "{out}");
    let bad_text = bad.to_string();
    let is_bad = |id: &Value| {
        repo.git_output(&[
            "merge-base",
            "--is-ancestor",
            &bad_text,
            id.as_str().unwrap(),
        ])
        .status
        .success()
    };
    let (first_bad, steps) = walk(&repo, &r, &mut s, is_bad, |_| {});
    assert_eq!(first_bad, bad_text);
    assert!(steps <= 14, "{steps} steps");
    run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main");
    let elapsed = t0.elapsed();
    assert!(elapsed.as_secs() < 30, "{elapsed:?}");
}

/// `core.autocrlf=true` and commits `c1`..`c8` of `f.txt` (LF in the repo) with lines that
/// change at every commit: the worktree has CRLF.
fn repo_with_autocrlf() -> (Repo, Vec<Oid>) {
    let repo = Repo::new();
    repo.git(&["config", "core.autocrlf", "true"]);
    let ids = (1..=8)
        .map(|i| {
            repo.commit_file(
                "f.txt",
                &format!("line {i}\r\nsecond\r\n"),
                &format!("c{i}"),
            )
        })
        .collect();
    (repo, ids)
}

#[test]
fn with_autocrlf_every_step_checks_out_crlf_and_leaves_nothing_modified() {
    let (repo, ids) = repo_with_autocrlf();
    assert_eq!(
        repo.git(&["cat-file", "blob", &format!("{}:f.txt", ids[2])]),
        "line 3\nsecond"
    );
    let (r, mut s) = open(&repo);
    start(&r, &mut s, ids[0]);
    let check = |current: &Value| {
        let n = number(&repo, current);
        assert_eq!(
            std::fs::read_to_string(repo.path().join("f.txt")).unwrap(),
            format!("line {n}\r\nsecond\r\n")
        );
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    };
    let (first_bad, _) = walk(&repo, &r, &mut s, |id| number(&repo, id) >= 7, check);
    assert_eq!(subject(&repo, &first_bad), "c7");
    run(&r, &mut s, "bisect.reset", json!({}));
    assert_eq!(
        std::fs::read_to_string(repo.path().join("f.txt")).unwrap(),
        "line 8\r\nsecond\r\n"
    );
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}
