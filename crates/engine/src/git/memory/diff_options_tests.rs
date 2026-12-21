//! Diff options (S66) on the `MemoryBackend`: `diff_with` with another context or whitespace
//! ignored, and the line writes (`apply_lines`, `discard_lines`) on a diff seen with another
//! context: the result must be the one of the default context, whatever the selection.

use super::*;
use crate::git::{DiffOptions, DiffWhitespace, DiscardLines};
use crate::test_util::three_versions;
use crate::{DiffSpec, GitIndex, GitRead, LineSelection, file_digest, file_digest_at};
use project_domain::{Diff, FileDiff, LineKind, LineRef, PatchDirection};

const PATH: &str = "f.txt";
/// 0 = no context at all, 100000 = the whole file.
const CONTEXTS: [u32; 7] = [0, 1, 2, 4, 10, 25, DiffOptions::MAX_CONTEXT];

fn p() -> RepoPath {
    RepoPath::from(PATH)
}

/// Thirty lines, `l1`..`l30`.
fn base() -> String {
    (1..=30).map(|n| format!("l{n}\n")).collect()
}

/// `base` changed at the start, in the middle (an insertion, then a removal next to two changed
/// lines) and at the end, where the last line also loses its newline.
fn changed() -> String {
    let mut out = String::new();
    for n in 1..=30 {
        match n {
            1 => out.push_str("L1\n"),
            10 => out.push_str("l10\nins a\nins b\n"),
            15 => {}
            16 | 17 => out.push_str(&format!("x{n}\n")),
            30 => out.push_str("L30\nend"),
            _ => out.push_str(&format!("l{n}\n")),
        }
    }
    out
}

fn spec(direction: PatchDirection) -> DiffSpec {
    let path = Some(p());
    match direction {
        PatchDirection::Stage => DiffSpec::Worktree { path },
        PatchDirection::Unstage => DiffSpec::Index { path },
    }
}

fn file(repo: &MemoryBackend, direction: PatchDirection, context: u32) -> FileDiff {
    let mut diff = repo
        .diff_with(&spec(direction), DiffOptions::with_context(context))
        .unwrap();
    assert_eq!(diff.files.len(), 1);
    diff.files.pop().unwrap()
}

/// The repo for a direction: the change is unstaged (stage, discard) or staged (unstage).
fn repo(direction: PatchDirection) -> MemoryBackend {
    match direction {
        PatchDirection::Stage => three_versions(PATH, &base(), &base(), &changed()),
        PatchDirection::Unstage => three_versions(PATH, &base(), &changed(), &changed()),
    }
}

/// Selections to try: each changed line alone, every other line, the first half, all.
fn selections(all: &[LineRef]) -> Vec<Vec<LineRef>> {
    let mut out: Vec<Vec<LineRef>> = all.iter().map(|r| vec![*r]).collect();
    out.push(all.iter().copied().step_by(2).collect());
    out.push(all.iter().copied().skip(1).step_by(2).collect());
    out.push(all[..all.len() / 2].to_vec());
    out.push(all.to_vec());
    out
}

#[test]
fn context_changes_the_hunks_not_the_changed_lines() {
    for direction in [PatchDirection::Stage, PatchDirection::Unstage] {
        let repo = repo(direction);
        let standard = file(&repo, direction, 3);
        assert_eq!(
            repo.diff(&spec(direction)).unwrap().files,
            std::slice::from_ref(&standard)
        );
        let changed = |f: &FileDiff| -> Vec<_> {
            f.hunks
                .iter()
                .flat_map(|h| h.lines.clone())
                .filter(|l| l.kind != LineKind::Context)
                .collect()
        };
        for context in CONTEXTS {
            let f = file(&repo, direction, context);
            assert_eq!(f.line_refs(), standard.line_refs(), "context {context}");
            assert_eq!(changed(&f), changed(&standard), "context {context}");
            assert_ne!(
                file_digest_at(&f, context),
                file_digest(&standard),
                "context {context}"
            );
        }
        // No context: four hunks of changed lines only; the insertion says after which line.
        let zero = file(&repo, direction, 0);
        assert_eq!(zero.hunks.len(), 4);
        assert!(
            zero.hunks
                .iter()
                .all(|h| h.lines.iter().all(|l| l.kind != LineKind::Context))
        );
        let insert = &zero.hunks[1];
        assert_eq!(
            (
                insert.old_start,
                insert.old_count,
                insert.new_start,
                insert.new_count
            ),
            (10, 0, 11, 2)
        );
        // Whole file: one hunk with every line of both sides.
        let whole = file(&repo, direction, DiffOptions::MAX_CONTEXT);
        assert_eq!(whole.hunks.len(), 1);
        assert_eq!(
            (whole.hunks[0].old_start, whole.hunks[0].old_count),
            (1, 30)
        );
        assert_eq!(whole.hunks[0].new_count, 32);
    }
}

/// A short file is whole in the diff with 3 and with 10 lines of context: equal `FileDiff`s,
/// different digests, and each digest is accepted only with its context.
#[test]
fn the_digest_covers_the_context() {
    let repo = three_versions(PATH, "a\nb\n", "a\nb\n", "a\nB\n");
    let (three, ten) = (
        file(&repo, PatchDirection::Stage, 3),
        file(&repo, PatchDirection::Stage, 10),
    );
    assert_eq!(three, ten);
    assert_eq!(file_digest_at(&three, 3), file_digest(&three));
    assert_ne!(file_digest_at(&ten, 10), file_digest(&three));
    let selection = |digest: String, context| LineSelection {
        path: p(),
        lines: three.line_refs(),
        digest,
        direction: PatchDirection::Stage,
        context,
    };
    for (digest_of, context) in [(10, 3), (3, 10), (0, 3), (3, 0)] {
        let mut tried = repo.clone();
        let err = tried
            .apply_lines(&selection(file_digest_at(&three, digest_of), context))
            .unwrap_err();
        assert!(matches!(err, EngineError::StaleDiff { .. }), "{err}");
        assert_eq!(tried, repo, "nothing written");
        let err = tried
            .discard_lines(&DiscardLines {
                path: p(),
                lines: three.line_refs(),
                digest: file_digest_at(&three, digest_of),
                context,
            })
            .unwrap_err();
        assert!(matches!(err, EngineError::StaleDiff { .. }), "{err}");
        assert_eq!(tried, repo, "nothing written");
    }
    let mut ok = repo.clone();
    ok.apply_lines(&selection(file_digest_at(&ten, 10), 10))
        .unwrap();
    assert_ne!(ok, repo);
}

/// Stage and unstage of any selection, chosen on a diff with any context, leave the repo (index,
/// worktree, backups) exactly as the same selection on the default diff.
#[test]
fn stage_and_unstage_do_not_depend_on_the_context() {
    for direction in [PatchDirection::Stage, PatchDirection::Unstage] {
        let start = repo(direction);
        let refs = file(&start, direction, 3).line_refs();
        for lines in selections(&refs) {
            let mut expected = start.clone();
            let backup = expected
                .apply_lines(&LineSelection {
                    path: p(),
                    lines: lines.clone(),
                    digest: file_digest(&file(&start, direction, 3)),
                    direction,
                    context: 3,
                })
                .unwrap();
            assert_ne!(expected, start);
            for context in CONTEXTS {
                let mut repo = start.clone();
                let seen = file(&repo, direction, context);
                let got = repo
                    .apply_lines(&LineSelection {
                        path: p(),
                        lines: lines.clone(),
                        digest: file_digest_at(&seen, context),
                        direction,
                        context,
                    })
                    .unwrap_or_else(|e| panic!("{direction:?} {lines:?} context {context}: {e}"));
                assert_eq!(got, backup, "{direction:?} {lines:?} context {context}");
                assert_eq!(repo, expected, "{direction:?} {lines:?} context {context}");
            }
        }
    }
}

/// The same for `discard_lines`: same worktree bytes, same backup, index untouched.
#[test]
fn discard_does_not_depend_on_the_context() {
    let start = repo(PatchDirection::Stage);
    let refs = file(&start, PatchDirection::Stage, 3).line_refs();
    for lines in selections(&refs) {
        // Discarding every line would be discarding the file: also the same with every context.
        let default = DiscardLines {
            path: p(),
            lines: lines.clone(),
            digest: file_digest(&file(&start, PatchDirection::Stage, 3)),
            context: 3,
        };
        let mut expected = start.clone();
        let outcome = expected.discard_lines(&default).unwrap();
        assert_eq!(expected.index_tree(), start.index_tree());
        for context in CONTEXTS {
            let mut repo = start.clone();
            let seen = file(&repo, PatchDirection::Stage, context);
            let got = repo
                .discard_lines(&DiscardLines {
                    digest: file_digest_at(&seen, context),
                    context,
                    ..default.clone()
                })
                .unwrap_or_else(|e| panic!("{lines:?} context {context}: {e}"));
            assert_eq!(got, outcome, "{lines:?} context {context}");
            assert_eq!(repo, expected, "{lines:?} context {context}");
        }
    }
}

/// The backup of a staged version that would be lost is saved whatever the context.
#[test]
fn the_index_backup_is_saved_with_another_context() {
    // `MM`: the staged version is neither in HEAD nor in the worktree.
    let staged = base().replace("l5\n", "five\n");
    let start = three_versions(PATH, &base(), &staged, &changed().replace("l5\n", "five\n"));
    for context in [0, 3, DiffOptions::MAX_CONTEXT] {
        let mut repo = start.clone();
        let seen = file(&repo, PatchDirection::Stage, context);
        let backup = repo
            .apply_lines(&LineSelection {
                path: p(),
                lines: vec![seen.line_refs()[0]],
                digest: file_digest_at(&seen, context),
                direction: PatchDirection::Stage,
                context,
            })
            .unwrap()
            .expect("a backup");
        let (name, versions) = repo.backups().last().unwrap();
        assert_eq!(*name, backup);
        assert_eq!(repo.blob(versions[0].oid).unwrap(), staged.as_bytes());

        // `worktree.discard_lines`: a failing backup writes nothing.
        let mut failing = start.clone();
        failing.fail_line_backups("disk full");
        let before = failing.clone();
        let err = failing
            .discard_lines(&DiscardLines {
                path: p(),
                lines: vec![seen.line_refs()[0]],
                digest: file_digest_at(&seen, context),
                context,
            })
            .unwrap_err();
        assert!(err.to_string().contains("disk full"), "{err}");
        assert_eq!(failing, before);
    }
}

/// Whitespace ignored: `-b` hides a changed indentation and trailing whitespace but shows
/// whitespace added where there was none; `-w` hides that too. A file with nothing else changed
/// is not listed; context lines carry the new side's text.
#[test]
fn whitespace_ignored() {
    let old = "keep\n  indent\ncd\ntrail\nreal\nlast";
    let new = "keep\n\t    indent\nc d\ntrail  \nREAL\nlast\n";
    let repo = three_versions(PATH, old, old, new);
    let read = |whitespace| {
        repo.diff_with(
            &spec(PatchDirection::Stage),
            DiffOptions {
                whitespace,
                context: 3,
            },
        )
        .unwrap()
    };
    let changed = |diff: &Diff| -> Vec<String> {
        diff.files[0]
            .hunks
            .iter()
            .flat_map(|h| &h.lines)
            .filter(|l| l.kind != LineKind::Context)
            .map(|l| {
                let sign = if l.kind == LineKind::Added { '+' } else { '-' };
                format!("{sign}{}", String::from_utf8_lossy(l.content.as_bytes()))
            })
            .collect()
    };
    assert_eq!(changed(&read(DiffWhitespace::Show)).len(), 10);
    let b = read(DiffWhitespace::IgnoreChange);
    assert_eq!(changed(&b), ["-cd", "+c d", "-real", "+REAL"]);
    let w = read(DiffWhitespace::IgnoreAll);
    assert_eq!(changed(&w), ["-real", "+REAL"]);
    // The context is the new side: the reindented line as it is now.
    let context: Vec<_> = w.files[0].hunks[0]
        .lines
        .iter()
        .filter(|l| l.kind == LineKind::Context)
        .map(|l| l.content.as_bytes().to_vec())
        .collect();
    assert!(context.contains(&b"\t    indent".to_vec()), "{context:?}");
    assert!(context.contains(&b"c d".to_vec()), "{context:?}");

    // Only whitespace changed: nothing to show, the file is not listed.
    let only = three_versions(PATH, "a\n  b\nc", "a\n  b\nc", "a\n\tb  \nc\n");
    let read = |whitespace| {
        only.diff_with(
            &spec(PatchDirection::Stage),
            DiffOptions {
                whitespace,
                context: 0,
            },
        )
        .unwrap()
    };
    assert_eq!(read(DiffWhitespace::Show).files.len(), 1);
    assert_eq!(read(DiffWhitespace::IgnoreChange).files, []);
    assert_eq!(read(DiffWhitespace::IgnoreAll).files, []);
}
