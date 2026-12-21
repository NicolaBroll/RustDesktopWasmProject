//! Integration tests of the diff options (S66) with the `CliBackend` on real repos:
//! `"whitespace"` (`git diff -b` / `-w`) and `"context"` of `diff.worktree`, `diff.index`,
//! `diff.commit` and `diff.range`, and the line commands (`index.stage_lines`,
//! `index.unstage_lines`, `worktree.discard_lines`) on a diff seen with another context: same
//! index, same worktree and same backup as with the default three lines; refused with whitespace
//! ignored. Only options git 2.30 has.

mod common;

use common::Repo;
use project_domain::{FileDiff, LineKind, LineRef};
use project_engine::{EngineError, Registry, Session};
use serde_json::{Value, json};
use std::sync::Arc;

const F: &str = "f.txt";
/// No context, more than the default, the whole file.
const CONTEXTS: [u32; 3] = [0, 10, 100_000];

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

fn write(repo: &Repo, file: &str, content: &[u8]) {
    std::fs::write(repo.path().join(file), content).unwrap();
}

fn bytes(repo: &Repo, file: &str) -> Vec<u8> {
    std::fs::read(repo.path().join(file)).unwrap()
}

/// The bytes of `rev:file` or, with an empty `rev`, of the staged `file`.
fn blob(repo: &Repo, rev: &str, file: &str) -> Vec<u8> {
    let out = repo.git_output(&["cat-file", "blob", &format!("{rev}:{file}")]);
    assert!(out.status.success(), "{rev}:{file}");
    out.stdout
}

fn backups(repo: &Repo) -> Vec<String> {
    repo.git(&[
        "for-each-ref",
        "--format=%(refname)",
        "refs/project/backup/",
    ])
    .lines()
    .map(str::to_owned)
    .collect()
}

/// A repo with `f.txt` committed as `head`, staged as `index` and on disk as `worktree`.
fn repo_with(head: &[u8], index: &[u8], worktree: &[u8]) -> Repo {
    let repo = Repo::new();
    write(&repo, F, head);
    repo.stage(&[F]);
    repo.commit("first");
    if index != head {
        write(&repo, F, index);
        repo.stage(&[F]);
    }
    write(&repo, F, worktree);
    repo
}

/// The changed lines of every file of a diff result, as `-old` / `+new` text.
fn changed(diff: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for file in diff["files"].as_array().unwrap() {
        let file: FileDiff = serde_json::from_value(file.clone()).unwrap();
        for line in file.hunks.iter().flat_map(|h| &h.lines) {
            let sign = match line.kind {
                LineKind::Context => continue,
                LineKind::Added => '+',
                LineKind::Removed => '-',
            };
            out.push(format!(
                "{sign}{}",
                String::from_utf8_lossy(line.content.as_bytes())
            ));
        }
    }
    out
}

/// The file `f.txt` of a diff command read with `context` (`None`: the parameter is left out).
fn seen(r: &Registry, s: &mut Session, id: &str, context: Option<u32>) -> (FileDiff, Value) {
    let mut params = json!({ "path": F });
    if let Some(context) = context {
        params["context"] = json!(context);
    }
    let diff = run(r, s, id, params);
    let file = diff["files"][0].clone();
    let digest = file["digest"].clone();
    assert!(digest.is_string(), "{id}: a digest");
    (serde_json::from_value(file).unwrap(), digest)
}

fn numbered(range: std::ops::RangeInclusive<u32>) -> String {
    range.map(|n| format!("line {n}\n")).collect()
}

/// Thirty lines changed at the start, in the middle (an insertion; then a removal next to two
/// changed lines) and at the end, where the last line also loses its newline.
/// `base` has LF or CRLF line endings; the result has the same.
fn scattered(base: &str) -> String {
    let crlf = base.contains("\r\n");
    let changed = base
        .replace("\r\n", "\n")
        .replace("line 1\n", "LINE 1\n")
        .replace("line 10\n", "line 10\nins a\nins b\n")
        .replace("line 15\n", "")
        .replace("line 16\nline 17\n", "x16\nx17\n")
        .replace("line 30\n", "LINE 30\nend");
    if crlf {
        changed.replace('\n', "\r\n")
    } else {
        changed
    }
}

// ---- whitespace ----

const SPACES_OLD: &str = "keep\n  indent\ncd\ntrail\nreal\nlast\n";
/// The indentation changed, whitespace added inside `cd`, trailing whitespace added, and one
/// real change.
const SPACES_NEW: &str = "keep\n\t    indent\nc d\ntrail  \nREAL\nlast\n";

/// What each `whitespace` value must show of `SPACES_OLD` → `SPACES_NEW`: `-b` still shows
/// whitespace added where there was none, `-w` hides it too.
fn check_whitespace(r: &Registry, s: &mut Session, id: &str, base: Value) {
    let read = |r: &Registry, s: &mut Session, extra: Value| {
        let mut params = base.clone();
        for (k, v) in extra.as_object().unwrap() {
            params[k] = v.clone();
        }
        run(r, s, id, params)
    };
    let show = read(r, s, json!({}));
    assert_eq!(
        changed(&show),
        [
            "-  indent",
            "-cd",
            "-trail",
            "-real",
            "+\t    indent",
            "+c d",
            "+trail  ",
            "+REAL"
        ],
        "{id}"
    );
    assert_eq!(
        show["options"],
        json!({ "whitespace": "show", "context": 3 })
    );
    assert_eq!(show.get("partial"), None, "{id}");
    assert_eq!(read(r, s, json!({ "whitespace": "show" })), show, "{id}");

    let b = read(r, s, json!({ "whitespace": "ignore_change" }));
    assert_eq!(changed(&b), ["-cd", "+c d", "-real", "+REAL"], "{id}");
    assert_eq!(
        b["options"],
        json!({ "whitespace": "ignore_change", "context": 3 })
    );
    let w = read(r, s, json!({ "whitespace": "ignore_all", "context": 1 }));
    assert_eq!(changed(&w), ["-real", "+REAL"], "{id}");
    assert_eq!(
        w["options"],
        json!({ "whitespace": "ignore_all", "context": 1 })
    );
    for ignored in [&b, &w] {
        assert_eq!(ignored["partial"], false, "{id}");
        for file in ignored["files"].as_array().unwrap() {
            assert_eq!(file.get("digest"), None, "{id}: no digest");
        }
    }
    // The context of `-w` is the new side: the line as it is now.
    let file: FileDiff = serde_json::from_value(w["files"][0].clone()).unwrap();
    let context: Vec<_> = file.hunks[0]
        .lines
        .iter()
        .filter(|l| l.kind == LineKind::Context)
        .map(|l| l.content.as_bytes().to_vec())
        .collect();
    assert_eq!(context, [b"trail  ".to_vec(), b"last".to_vec()], "{id}");
}

#[test]
fn whitespace_ignored_in_the_four_diffs() {
    // `only.txt` changes only in indentation: hidden altogether by both options.
    let repo = Repo::new();
    repo.write(F, SPACES_OLD);
    repo.write("only.txt", "a\n  b\nc\n");
    repo.stage(&[F, "only.txt"]);
    let first = repo.commit("first");
    repo.write(F, SPACES_NEW);
    repo.write("only.txt", "a\n\tb\nc\n");
    let (r, mut s) = open(&repo);

    check_whitespace(&r, &mut s, "diff.worktree", json!({ "path": F }));
    let files = |diff: &Value| -> Vec<String> {
        diff["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["new_path"].as_str().unwrap().to_owned())
            .collect()
    };
    let all = run(&r, &mut s, "diff.worktree", json!({}));
    assert_eq!(files(&all), [F, "only.txt"]);
    for whitespace in ["ignore_change", "ignore_all"] {
        let params = json!({ "whitespace": whitespace });
        let diff = run(&r, &mut s, "diff.worktree", params);
        assert_eq!(files(&diff), [F], "{whitespace}: `only.txt` is not listed");
        let params = json!({ "whitespace": whitespace, "path": "only.txt" });
        let diff = run(&r, &mut s, "diff.worktree", params);
        assert_eq!(diff["files"], json!([]), "{whitespace}");
        assert_eq!(diff["partial"], false);
    }

    repo.stage(&[F, "only.txt"]);
    check_whitespace(&r, &mut s, "diff.index", json!({ "path": F }));
    let second = repo.commit("second");
    check_whitespace(
        &r,
        &mut s,
        "diff.commit",
        json!({ "id": "HEAD", "path": F }),
    );
    let range = json!({ "from": first.to_string(), "to": second.to_string(), "path": F });
    check_whitespace(&r, &mut s, "diff.range", range.clone());
    let mut params = range;
    params["whitespace"] = json!("ignore_all");
    params.as_object_mut().unwrap().remove("path");
    let diff = run(&r, &mut s, "diff.range", params);
    assert_eq!(files(&diff), [F]);
    assert_eq!(diff["from"], first.to_string());
    // The reads left the index alone.
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

/// A file whose content changed only in whitespace but whose mode changed too stays listed,
/// without hunks.
#[cfg(unix)]
#[test]
fn whitespace_only_change_with_a_mode_change_is_listed_without_hunks() {
    use std::os::unix::fs::PermissionsExt;
    let repo = repo_with(b"a\n  b\n", b"a\n  b\n", b"a\n\tb\n");
    let path = repo.path().join(F);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (r, mut s) = open(&repo);
    let diff = run(
        &r,
        &mut s,
        "diff.worktree",
        json!({ "whitespace": "ignore_all" }),
    );
    let file: FileDiff = serde_json::from_value(diff["files"][0].clone()).unwrap();
    assert_eq!(
        (file.old_mode, file.new_mode),
        (Some(0o100644), Some(0o100755))
    );
    assert!(file.hunks.is_empty(), "{file:?}");
    assert_eq!(diff["files"][0].get("digest"), None);
}

#[test]
fn crlf_line_endings_are_whitespace_at_the_end_of_a_line() {
    // No conversion: the blobs have the bytes written.
    let old = b"one\r\ntwo\r\nthree\r\nfour\r\n";
    let new = b"one\r\ntwo\nTHREE\r\nfour\r\n";
    let repo = repo_with(old, old, new);
    let (r, mut s) = open(&repo);
    let show = run(&r, &mut s, "diff.worktree", json!({}));
    assert_eq!(
        changed(&show),
        ["-two\r", "-three\r", "+two", "+THREE\r"],
        "every byte counts"
    );
    for whitespace in ["ignore_change", "ignore_all"] {
        let diff = run(
            &r,
            &mut s,
            "diff.worktree",
            json!({ "whitespace": whitespace }),
        );
        assert_eq!(changed(&diff), ["-three\r", "+THREE\r"], "{whitespace}");
        assert_eq!(diff["partial"], false);
    }
}

// ---- context ----

#[test]
fn context_zero_and_whole_file() {
    let base = numbered(1..=30);
    let repo = repo_with(
        base.as_bytes(),
        base.as_bytes(),
        scattered(&base).as_bytes(),
    );
    // The user's `diff.context` never decides: only the parameter does.
    repo.git(&["config", "diff.context", "7"]);
    let (r, mut s) = open(&repo);

    let (default, default_digest) = seen(&r, &mut s, "diff.worktree", None);
    assert_eq!(default.hunks.len(), 3, "start, middle (merged), end");
    let (three, three_digest) = seen(&r, &mut s, "diff.worktree", Some(3));
    assert_eq!((&three, &three_digest), (&default, &default_digest));

    let (zero, zero_digest) = seen(&r, &mut s, "diff.worktree", Some(0));
    assert_eq!(zero.hunks.len(), 4);
    assert!(
        zero.hunks
            .iter()
            .flat_map(|h| &h.lines)
            .all(|l| l.kind != LineKind::Context)
    );
    // The insertion: after old line 10, no old line.
    let insert = &zero.hunks[1];
    assert_eq!((insert.old_start, insert.old_count), (10, 0));
    assert_eq!((insert.new_start, insert.new_count), (11, 2));
    assert_ne!(zero_digest, default_digest);

    let (whole, whole_digest) = seen(&r, &mut s, "diff.worktree", Some(100_000));
    assert_eq!(whole.hunks.len(), 1);
    let hunk = &whole.hunks[0];
    assert_eq!(
        (hunk.old_start, hunk.old_count, hunk.new_count),
        (1, 30, 32)
    );
    assert!(hunk.lines.last().unwrap().no_newline);
    assert_ne!(whole_digest, default_digest);

    // The changed lines and their numbers are the same in all of them.
    for other in [&zero, &whole] {
        assert_eq!(other.line_refs(), default.line_refs());
    }
    assert_eq!(default.line_refs().len(), 12);

    // The other three diffs take the option too.
    repo.stage(&[F]);
    let count = |r: &Registry, s: &mut Session, id: &str, mut params: Value, context: u32| {
        params["context"] = json!(context);
        let diff = run(r, s, id, params);
        assert_eq!(diff["options"]["context"], context, "{id}");
        diff["files"][0]["hunks"].as_array().unwrap().len()
    };
    for (context, hunks) in [(0, 4), (3, 3), (100_000, 1)] {
        assert_eq!(count(&r, &mut s, "diff.index", json!({}), context), hunks);
    }
    let first = repo.rev("HEAD");
    let second = repo.commit("second");
    for (context, hunks) in [(0, 4), (3, 3), (100_000, 1)] {
        let commit = json!({ "id": "HEAD" });
        assert_eq!(count(&r, &mut s, "diff.commit", commit, context), hunks);
        let range = json!({ "from": first.to_string(), "to": second.to_string() });
        assert_eq!(count(&r, &mut s, "diff.range", range, context), hunks);
    }
}

// ---- line commands ----

/// Which line command, and the diff its lines come from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Lines {
    Stage,
    Unstage,
    Discard,
}

impl Lines {
    fn id(self) -> &'static str {
        match self {
            Lines::Stage => "index.stage_lines",
            Lines::Unstage => "index.unstage_lines",
            Lines::Discard => "worktree.discard_lines",
        }
    }

    fn diff(self) -> &'static str {
        match self {
            Lines::Unstage => "diff.index",
            _ => "diff.worktree",
        }
    }

    /// The scattered change of `base`, unstaged (stage, discard) or staged (unstage). For stage
    /// and unstage the file is `MM` (another line differs between the three versions), so the
    /// staged version is saved in a backup first.
    fn repo(self, base: &str) -> Repo {
        let changed = scattered(base);
        match self {
            Lines::Stage => {
                let staged = base.replace("line 23", "staged 23");
                let worktree = changed.replace("line 23", "staged 23");
                repo_with(base.as_bytes(), staged.as_bytes(), worktree.as_bytes())
            }
            Lines::Unstage => {
                let worktree = changed.replace("line 23", "worktree 23");
                repo_with(base.as_bytes(), changed.as_bytes(), worktree.as_bytes())
            }
            Lines::Discard => repo_with(base.as_bytes(), base.as_bytes(), changed.as_bytes()),
        }
    }

    fn params(self, lines: &[LineRef], digest: &Value, context: Option<u32>) -> Value {
        let mut params = json!({ "path": F, "lines": lines, "digest": digest });
        if let Some(context) = context {
            params["context"] = json!(context);
        }
        if self == Lines::Discard {
            params["confirm"] = json!(true);
        }
        params
    }
}

/// What a line command left: the staged bytes, the bytes on disk, and the bytes of the backup
/// it saved (the staged version for the index commands, the file for the discard).
#[derive(Debug, PartialEq)]
struct Left {
    index: Vec<u8>,
    worktree: Vec<u8>,
    backup: Option<Vec<u8>>,
}

/// Runs the command on a fresh repo with the lines `pick` chooses among the changed lines of
/// the diff read with `context`.
fn apply(
    kind: Lines,
    base: &str,
    context: Option<u32>,
    pick: &dyn Fn(&[LineRef]) -> Vec<LineRef>,
) -> Left {
    let repo = kind.repo(base);
    let (r, mut s) = open(&repo);
    let staged_before = blob(&repo, "", F);
    let worktree_before = bytes(&repo, F);
    let (file, digest) = seen(&r, &mut s, kind.diff(), context);
    let lines = pick(&file.line_refs());
    let out = run(&r, &mut s, kind.id(), kind.params(&lines, &digest, context));
    let refs = backups(&repo);
    let backup = out["backup"].as_str().map(|name| {
        assert_eq!(refs, [name], "{kind:?}: one backup, the one returned");
        blob(&repo, name, F)
    });
    let left = Left {
        index: blob(&repo, "", F),
        worktree: bytes(&repo, F),
        backup,
    };
    // Each command writes one side only, and its backup holds what that side had.
    match kind {
        Lines::Discard => {
            assert_eq!(left.index, staged_before, "{kind:?}: index untouched");
            assert_eq!(left.backup.as_deref(), Some(&worktree_before[..]));
            assert_ne!(left.worktree, worktree_before);
        }
        _ => {
            assert_eq!(
                left.worktree, worktree_before,
                "{kind:?}: worktree untouched"
            );
            assert_eq!(left.backup.as_deref(), Some(&staged_before[..]), "{kind:?}");
            assert_ne!(left.index, staged_before);
        }
    }
    left
}

/// Chooses lines among the changed lines of a diff.
type Pick = Box<dyn Fn(&[LineRef]) -> Vec<LineRef>>;

/// The selections tried: a line of the hunk at the start of the file, the insertion, part of
/// the middle hunk, the lines at the end of the file (the last without newline), every other
/// line, all.
fn picks() -> Vec<(&'static str, Pick)> {
    vec![
        ("first added line", Box::new(|all| vec![all[1]])),
        ("first removed line", Box::new(|all| vec![all[0]])),
        ("the insertion", Box::new(|all| all[2..4].to_vec())),
        ("half of the insertion", Box::new(|all| vec![all[3]])),
        (
            "part of the middle hunk",
            Box::new(|all| vec![all[4], all[6], all[7]]),
        ),
        (
            "the end of the file",
            Box::new(|all| all[all.len() - 3..].to_vec()),
        ),
        (
            "the last line only",
            Box::new(|all| vec![all[all.len() - 1]]),
        ),
        (
            "every other line",
            Box::new(|all| all.iter().copied().step_by(2).collect()),
        ),
        ("all", Box::new(|all| all.to_vec())),
    ]
}

fn same_result_for_every_context(kind: Lines, base: &str) {
    for (name, pick) in picks() {
        let expected = apply(kind, base, None, &*pick);
        for context in CONTEXTS {
            let got = apply(kind, base, Some(context), &*pick);
            assert_eq!(got, expected, "{kind:?}, {name}, context {context}");
        }
    }
}

#[test]
fn stage_lines_gives_the_same_index_for_every_context() {
    same_result_for_every_context(Lines::Stage, &numbered(1..=30));
}

#[test]
fn unstage_lines_gives_the_same_index_for_every_context() {
    same_result_for_every_context(Lines::Unstage, &numbered(1..=30));
}

#[test]
fn discard_lines_gives_the_same_worktree_for_every_context() {
    same_result_for_every_context(Lines::Discard, &numbered(1..=30));
}

/// The same with CRLF line endings in the blobs and on disk (no conversion): the bytes of the
/// lines that were not chosen are untouched.
#[test]
fn line_commands_on_a_crlf_file_for_every_context() {
    let base = numbered(1..=30).replace('\n', "\r\n");
    assert!(scattered(&base).contains("ins a\r\nins b\r\n"));
    for kind in [Lines::Stage, Lines::Unstage, Lines::Discard] {
        let pick = |all: &[LineRef]| vec![all[1], all[3], all[5], all[all.len() - 1]];
        let expected = apply(kind, &base, None, &pick);
        let written = match kind {
            Lines::Discard => &expected.worktree,
            _ => &expected.index,
        };
        assert!(written.windows(2).any(|w| w == b"\r\n"));
        for context in CONTEXTS {
            let got = apply(kind, &base, Some(context), &pick);
            assert_eq!(got, expected, "{kind:?} context {context}");
        }
    }
}

/// CRLF on disk and LF in the blobs (`core.autocrlf=true`): discarding lines chosen on a
/// zero-context diff writes CRLF back, as with the default context.
#[test]
fn discard_lines_with_autocrlf_and_another_context() {
    let base = numbered(1..=30);
    let result = |context: Option<u32>| {
        let repo = Repo::new();
        repo.git(&["config", "core.autocrlf", "true"]);
        write(&repo, F, base.replace('\n', "\r\n").as_bytes());
        repo.stage(&[F]);
        repo.commit("first");
        assert_eq!(blob(&repo, "HEAD", F), base.as_bytes(), "LF in the blob");
        let now = scattered(&base).replace('\n', "\r\n");
        write(&repo, F, now.as_bytes());
        let (r, mut s) = open(&repo);
        let (file, digest) = seen(&r, &mut s, "diff.worktree", context);
        let refs = file.line_refs();
        let lines = [refs[0], refs[1], refs[3]];
        let params = Lines::Discard.params(&lines, &digest, context);
        run(&r, &mut s, "worktree.discard_lines", params);
        bytes(&repo, F)
    };
    let expected = result(None);
    let text = String::from_utf8(expected.clone()).unwrap();
    assert!(text.starts_with("line 1\r\nline 2\r\n"), "{text:?}");
    assert!(text.contains("line 10\r\nins a\r\nline 11\r\n"), "{text:?}");
    for context in CONTEXTS {
        assert_eq!(result(Some(context)), expected, "context {context}");
    }
}

/// A file with a name git must quote, in a folder: the path reaches git as it is with every
/// context.
#[test]
fn stage_lines_of_a_file_with_a_special_name_and_no_context() {
    let name = "dir with space/-dash \"q\".txt";
    let result = |context: Option<u32>| {
        let repo = Repo::new();
        let base = numbered(1..=12);
        repo.write(name, &base);
        repo.git(&["add", "--", name]);
        repo.commit("first");
        repo.write(name, &base.replace("line 6\n", "six\nseven\n"));
        let (r, mut s) = open(&repo);
        let mut params = json!({ "path": name });
        if let Some(context) = context {
            params["context"] = json!(context);
        }
        let diff = run(&r, &mut s, "diff.worktree", params.clone());
        params["digest"] = diff["files"][0]["digest"].clone();
        params["lines"] = json!([{ "new": 7 }]);
        run(&r, &mut s, "index.stage_lines", params);
        blob(&repo, "", name)
    };
    let expected = result(None);
    assert_eq!(
        String::from_utf8(expected.clone()).unwrap(),
        numbered(1..=12).replace("line 6\n", "line 6\nseven\n")
    );
    for context in CONTEXTS {
        assert_eq!(result(Some(context)), expected, "context {context}");
    }
}

/// Everything the repo holds that a line command could change.
fn state(repo: &Repo) -> (String, Vec<u8>, Vec<String>) {
    (repo.git(&["ls-files", "-s"]), bytes(repo, F), backups(repo))
}

/// The digest belongs to the diff with its context: with another one the diff is stale and
/// nothing is written, even when the two diffs are the same (a short file, whole in both).
#[test]
fn the_digest_of_one_context_is_stale_with_another() {
    for kind in [Lines::Stage, Lines::Unstage, Lines::Discard] {
        let repo = kind.repo("a\nb\nline 1\nline 23\nz\n");
        let (r, mut s) = open(&repo);
        let before = state(&repo);
        let (three, digest_3) = seen(&r, &mut s, kind.diff(), None);
        let (ten, digest_10) = seen(&r, &mut s, kind.diff(), Some(10));
        let (zero, digest_0) = seen(&r, &mut s, kind.diff(), Some(0));
        assert_eq!(three, ten, "the short file is whole in both");
        assert_ne!(digest_3, digest_10);
        assert_ne!(three, zero);
        let lines = three.line_refs();
        for (digest, context) in [
            (&digest_10, None),
            (&digest_10, Some(3)),
            (&digest_3, Some(10)),
            (&digest_0, None),
            (&digest_3, Some(0)),
            (&digest_0, Some(100_000)),
        ] {
            let params = kind.params(&lines[..1], digest, context);
            let err = r.run(kind.id(), &mut s, params).unwrap_err();
            assert!(
                matches!(err, EngineError::StaleDiff { .. }),
                "{kind:?} {context:?}: {err}"
            );
            assert_eq!(state(&repo), before, "{kind:?}: nothing written");
        }
        // Each digest with its own context is accepted.
        run(
            &r,
            &mut s,
            kind.id(),
            kind.params(&lines[..1], &digest_10, Some(10)),
        );
        assert_ne!(state(&repo), before);
    }
}

/// A diff read with whitespace ignored gives no digest; the line commands refuse the option
/// whatever digest and context come with it, before anything is read or written.
#[test]
fn line_commands_refuse_a_diff_with_whitespace_ignored() {
    for kind in [Lines::Stage, Lines::Unstage, Lines::Discard] {
        let repo = kind.repo(&numbered(1..=30));
        let (r, mut s) = open(&repo);
        let before = state(&repo);
        let (file, digest) = seen(&r, &mut s, kind.diff(), None);
        let lines = file.line_refs();
        for whitespace in ["ignore_change", "ignore_all"] {
            let read = json!({ "path": F, "whitespace": whitespace });
            let ignored = run(&r, &mut s, kind.diff(), read);
            assert_eq!(ignored["partial"], false);
            assert_eq!(ignored["files"][0].get("digest"), None);
            for context in [None, Some(0), Some(10)] {
                let mut params = kind.params(&lines[..1], &digest, context);
                params["whitespace"] = json!(whitespace);
                for confirm in [true, false] {
                    if kind == Lines::Discard {
                        params["confirm"] = json!(confirm);
                    }
                    let err = r.run(kind.id(), &mut s, params.clone()).unwrap_err();
                    let EngineError::InvalidParams { id, reason } = &err else {
                        panic!("{kind:?} {whitespace}: {err}");
                    };
                    assert_eq!(*id, kind.id());
                    assert_eq!(reason.key(), "engine-lines-whitespace-ignored");
                    assert_eq!(state(&repo), before, "{kind:?}: nothing written");
                }
            }
        }
        // `"whitespace": "show"` is the default said aloud.
        let mut params = kind.params(&lines[..1], &digest, None);
        params["whitespace"] = json!("show");
        run(&r, &mut s, kind.id(), params);
        assert_ne!(state(&repo), before);
    }
}

/// The safety of the write does not depend on the context: a locked index is reported without
/// writing or saving a backup, and a discard without `confirm` only says what would be lost.
#[test]
fn refusals_are_the_same_with_another_context() {
    for context in CONTEXTS {
        for kind in [Lines::Stage, Lines::Unstage] {
            let repo = kind.repo(&numbered(1..=30));
            let (r, mut s) = open(&repo);
            let (file, digest) = seen(&r, &mut s, kind.diff(), Some(context));
            let before = state(&repo);
            let lock = repo.path().join(".git/index.lock");
            std::fs::write(&lock, b"").unwrap();
            let params = kind.params(&file.line_refs()[..2], &digest, Some(context));
            let err = r.run(kind.id(), &mut s, params.clone()).unwrap_err();
            assert!(
                matches!(err, EngineError::IndexLocked { .. }),
                "{kind:?}: {err}"
            );
            std::fs::remove_file(&lock).unwrap();
            assert_eq!(state(&repo), before, "{kind:?} context {context}");
            // A line that is context in the diff seen is not a changed line.
            let mut wrong = params;
            wrong["lines"] = json!([{ "old": 5 }]);
            let err = r.run(kind.id(), &mut s, wrong).unwrap_err();
            assert!(matches!(err, EngineError::InvalidParams { .. }), "{err}");
            assert_eq!(state(&repo), before);
        }

        let repo = Lines::Discard.repo(&numbered(1..=30));
        let (r, mut s) = open(&repo);
        let (file, digest) = seen(&r, &mut s, "diff.worktree", Some(context));
        let before = state(&repo);
        let mut params = Lines::Discard.params(&file.line_refs()[..2], &digest, Some(context));
        params.as_object_mut().unwrap().remove("confirm");
        let err = r
            .run("worktree.discard_lines", &mut s, params.clone())
            .unwrap_err();
        assert!(matches!(err, EngineError::ConfirmRequired { .. }), "{err}");
        assert!(err.to_string().contains("1 changed line"), "{err}");
        assert_eq!(state(&repo), before, "context {context}");

        // With `confirm`: written, and `edit.undo` puts the bytes back from the backup.
        params["confirm"] = json!(true);
        run(&r, &mut s, "worktree.discard_lines", params);
        assert_ne!(bytes(&repo, F), before.1);
        run(&r, &mut s, "edit.undo", json!({}));
        assert_eq!(bytes(&repo, F), before.1, "context {context}");
        assert_eq!(repo.git(&["ls-files", "-s"]), before.0);
    }
}

/// The file changes on disk after the diff was read: stale, whatever the context.
#[test]
fn a_file_changed_after_the_read_is_stale_with_another_context() {
    for context in CONTEXTS {
        for kind in [Lines::Stage, Lines::Discard] {
            let base = numbered(1..=30);
            let repo = kind.repo(&base);
            let (r, mut s) = open(&repo);
            let (file, digest) = seen(&r, &mut s, "diff.worktree", Some(context));
            let mut now = bytes(&repo, F);
            now.extend_from_slice(b"\none more\n");
            write(&repo, F, &now);
            let before = state(&repo);
            let params = kind.params(&file.line_refs()[..1], &digest, Some(context));
            let err = r.run(kind.id(), &mut s, params).unwrap_err();
            assert!(
                matches!(err, EngineError::StaleDiff { .. }),
                "{kind:?}: {err}"
            );
            assert_eq!(state(&repo), before, "{kind:?} context {context}");
        }
    }
}

/// A hunk without context that only removes (`@@ -5 +4,0 @@`) stages like the default diff.
#[test]
fn stage_a_removal_alone_read_without_context() {
    let base = numbered(1..=30);
    let without: String =
        base.lines()
            .filter(|l| *l != "line 5")
            .fold(String::new(), |mut s, l| {
                s.push_str(l);
                s.push('\n');
                s
            });
    assert_ne!(without, base);
    let repo = repo_with(base.as_bytes(), base.as_bytes(), without.as_bytes());
    let (r, mut s) = open(&repo);
    let (file, digest) = seen(&r, &mut s, "diff.worktree", Some(0));
    assert!(
        file.hunks
            .iter()
            .flat_map(|h| &h.lines)
            .all(|l| l.kind == LineKind::Removed),
        "{file:?}"
    );
    let params = Lines::Stage.params(&file.line_refs(), &digest, Some(0));
    run(&r, &mut s, "index.stage_lines", params);
    assert_eq!(blob(&repo, "", F), without.as_bytes());
}

/// In a run of equal lines git may place the same change on other lines without context than
/// with the standard one: the command then refuses, says why and writes nothing. If this git
/// places it on the same lines, the lines are staged.
#[test]
fn a_change_placed_elsewhere_without_context_is_refused_with_its_reason() {
    let base = "x\n".repeat(2000);
    let more = "x\n".repeat(2001);
    let repo = repo_with(base.as_bytes(), base.as_bytes(), more.as_bytes());
    let (r, mut s) = open(&repo);
    let (file, digest) = seen(&r, &mut s, "diff.worktree", Some(0));
    let before = state(&repo);
    let params = Lines::Stage.params(&file.line_refs(), &digest, Some(0));
    match r.run("index.stage_lines", &mut s, params) {
        Ok(_) => assert_eq!(blob(&repo, "", F), more.as_bytes()),
        Err(EngineError::StaleDiff { reason, .. }) => {
            assert_eq!(reason.key(), "engine-lines-context-mismatch");
            assert_eq!(state(&repo), before);
        }
        Err(other) => panic!("{other}"),
    }
    // With the default context the same change is staged.
    let (file, digest) = seen(&r, &mut s, "diff.worktree", None);
    let params = Lines::Stage.params(&file.line_refs(), &digest, None);
    run(&r, &mut s, "index.stage_lines", params);
    assert_eq!(blob(&repo, "", F), more.as_bytes());
}
