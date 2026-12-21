//! Diff options (S66) through the commands, on the `MemoryBackend` (with real git:
//! `crates/git/tests/diff_options.rs`): `whitespace` and `context` of `diff.*`, the `options` and
//! `partial` fields of the results, and the line commands with the context of the diff seen.

use super::snapshot_tests::{opened_with, run};
use super::{DiffRangeResult, DiffResult, DiffWithDigests};
use crate::test_util::{same, three_versions};
use crate::{DiffOptions, DiffWhitespace, EngineError, MemoryBackend, Registry, Session};
use serde_json::{Value, json};

const PATH: &str = "f.txt";

fn lines(from: u32, to: u32) -> String {
    (from..=to).map(|n| format!("l{n}\n")).collect()
}

/// Twenty lines; staged: line 3 changed; worktree: also line 18 changed and one appended.
fn repo() -> MemoryBackend {
    let head = lines(1, 20);
    let index = head.replace("l3\n", "three\n");
    let worktree = index.replace("l18\n", "eighteen\n") + "more\n";
    three_versions(PATH, &head, &index, &worktree)
}

fn invalid(r: &Registry, s: &mut Session, id: &str, params: Value) -> (String, String) {
    match r.run(id, s, params.clone()) {
        Err(EngineError::InvalidParams { id: got, reason }) => {
            assert_eq!(got, id);
            (reason.key().to_owned(), reason.to_string())
        }
        other => panic!("{id} {params}: {other:?}"),
    }
}

const DIFFS: [(&str, &str); 4] = [
    ("diff.worktree", "{}"),
    ("diff.index", "{}"),
    ("diff.commit", r#"{"id":"HEAD"}"#),
    ("diff.range", r#"{"from":"HEAD","to":"HEAD"}"#),
];

fn with(base: &str, extra: Value) -> Value {
    let mut params: Value = serde_json::from_str(base).unwrap();
    for (k, v) in extra.as_object().unwrap() {
        params[k] = v.clone();
    }
    params
}

#[test]
fn every_diff_says_its_options() {
    let (r, mut s) = opened_with(repo());
    for (id, base) in DIFFS {
        let out = run(&r, &mut s, id, with(base, json!({})));
        assert_eq!(
            out["options"],
            json!({ "whitespace": "show", "context": 3 }),
            "{id}"
        );
        assert_eq!(
            out.get("partial"),
            None,
            "{id}: only when whitespace is ignored"
        );
        for (whitespace, context) in [("ignore_change", 0), ("ignore_all", 100_000), ("show", 7)] {
            let extra = json!({ "whitespace": whitespace, "context": context });
            let out = run(&r, &mut s, id, with(base, extra.clone()));
            assert_eq!(out["options"], extra, "{id}");
            let partial = (whitespace != "show").then_some(json!(false));
            assert_eq!(out.get("partial"), partial.as_ref(), "{id} {whitespace}");
            // The typed results read the JSON back and give it again.
            let options = match id {
                "diff.commit" => same::<DiffResult>(out).options,
                "diff.range" => same::<DiffRangeResult>(out).options,
                _ => same::<DiffWithDigests>(out).options,
            };
            assert_eq!(options.context, context);
            assert_eq!(options.partial(), whitespace == "show");
        }
    }
    assert_eq!(
        serde_json::to_value(DiffOptions {
            whitespace: DiffWhitespace::IgnoreChange,
            context: 3
        })
        .unwrap(),
        json!({ "whitespace": "ignore_change", "context": 3 })
    );
}

#[test]
fn context_out_of_range_and_unknown_whitespace_are_parameter_errors() {
    let (r, mut s) = opened_with(repo());
    let lines = [
        (
            "index.stage_lines",
            r#"{"path":"f.txt","lines":[{"new":18}],"digest":"x"}"#,
        ),
        (
            "index.unstage_lines",
            r#"{"path":"f.txt","lines":[{"new":3}],"digest":"x"}"#,
        ),
        (
            "worktree.discard_lines",
            r#"{"path":"f.txt","lines":[{"new":18}],"digest":"x","confirm":true}"#,
        ),
    ];
    for (id, base) in DIFFS.into_iter().chain(lines) {
        let (key, text) = invalid(&r, &mut s, id, with(base, json!({ "context": 100_001 })));
        assert_eq!(key, "engine-diff-context-range", "{id}");
        assert!(text.contains("100001") && text.contains("100000"), "{text}");
        for bad in [
            json!({ "context": -1 }),
            json!({ "context": 1.5 }),
            json!({ "context": "3" }),
            json!({ "whitespace": "ignore" }),
            json!({ "whitespace": true }),
            json!({ "ignore_whitespace": true }),
        ] {
            let err = r.run(id, &mut s, with(base, bad.clone())).unwrap_err();
            assert!(
                matches!(err, EngineError::InvalidParams { .. }),
                "{id} {bad}: {err}"
            );
        }
    }
    // The ends of the range are valid.
    for context in [0, 100_000] {
        run(&r, &mut s, "diff.worktree", json!({ "context": context }));
    }
}

/// With whitespace ignored no file has a digest; with another context the digest is the one of
/// that context, and the line commands accept it only with it.
#[test]
fn digests_follow_the_options() {
    let (r, mut s) = opened_with(repo());
    for id in ["diff.worktree", "diff.index"] {
        let digest = |r: &Registry, s: &mut Session, params: Value| {
            run(r, s, id, params)["files"][0].get("digest").cloned()
        };
        let default = digest(&r, &mut s, json!({})).expect("digest");
        assert_eq!(
            digest(&r, &mut s, json!({ "context": 3 })),
            Some(default.clone())
        );
        let zero = digest(&r, &mut s, json!({ "context": 0 })).expect("digest");
        assert_ne!(zero, default);
        for whitespace in ["ignore_change", "ignore_all"] {
            let params = json!({ "whitespace": whitespace });
            let out = run(&r, &mut s, id, params.clone());
            assert_eq!(out["files"].as_array().unwrap().len(), 1, "{id}");
            assert_eq!(digest(&r, &mut s, params), None, "{id} {whitespace}");
            let typed: DiffWithDigests = same(out);
            assert_eq!(typed.files[0].digest, None);
            assert_eq!(typed.partial, Some(false));
        }
    }
}

/// The three line commands refuse a diff with whitespace ignored, whatever else they are given
/// (even the digest of the real diff, even without `confirm`), and write nothing.
#[test]
fn line_commands_refuse_whitespace_ignored() {
    let (r, mut s) = opened_with(repo());
    let diff = run(&r, &mut s, "diff.worktree", json!({ "path": PATH }));
    let staged = run(&r, &mut s, "diff.index", json!({ "path": PATH }));
    let status = run(&r, &mut s, "repo.status", json!({}));
    let cases = [
        ("index.stage_lines", &diff, json!([{ "new": 18 }]), None),
        ("index.unstage_lines", &staged, json!([{ "new": 3 }]), None),
        (
            "worktree.discard_lines",
            &diff,
            json!([{ "new": 18 }]),
            Some(true),
        ),
        (
            "worktree.discard_lines",
            &diff,
            json!([{ "new": 18 }]),
            Some(false),
        ),
    ];
    for (id, read, lines, confirm) in &cases {
        let mut params = json!({
            "path": PATH,
            "lines": lines,
            "digest": read["files"][0]["digest"],
        });
        if let Some(confirm) = confirm {
            params["confirm"] = json!(confirm);
        }
        for whitespace in ["ignore_change", "ignore_all"] {
            for context in [None, Some(0), Some(10)] {
                let mut refused = params.clone();
                refused["whitespace"] = json!(whitespace);
                if let Some(context) = context {
                    refused["context"] = json!(context);
                }
                let (key, text) = invalid(&r, &mut s, id, refused);
                assert_eq!(key, "engine-lines-whitespace-ignored", "{id}");
                assert!(text.contains("whitespace ignored"), "{text}");
            }
        }
        assert_eq!(run(&r, &mut s, "repo.status", json!({})), status, "{id}");
        assert_eq!(
            run(&r, &mut s, "diff.worktree", json!({ "path": PATH })),
            diff
        );
        assert_eq!(
            run(&r, &mut s, "diff.index", json!({ "path": PATH })),
            staged
        );
    }
    // `"whitespace": "show"` is the default said aloud: accepted.
    let (id, read, lines, _) = &cases[0];
    let params = json!({
        "path": PATH,
        "lines": lines,
        "digest": read["files"][0]["digest"],
        "whitespace": "show",
    });
    run(&r, &mut s, id, params);
}

/// Each line command, with lines and digest of a diff read with context 0, 10 or the whole
/// file, leaves the same staged and unstaged changes as with the default diff; the digest of one
/// context is stale with another. `worktree.discard_lines` still asks for `confirm` first, and
/// its undo puts the bytes back.
#[test]
fn line_commands_with_the_context_of_the_diff_seen() {
    let state = |r: &Registry, s: &mut Session| {
        let whole = json!({ "path": PATH, "context": 100_000 });
        (
            run(r, s, "diff.index", whole.clone())["files"].clone(),
            run(r, s, "diff.worktree", whole)["files"].clone(),
        )
    };
    let cases = [
        (
            "index.stage_lines",
            "diff.worktree",
            json!([{ "new": 21 }, { "old": 18 }]),
        ),
        ("index.unstage_lines", "diff.index", json!([{ "new": 3 }])),
        (
            "worktree.discard_lines",
            "diff.worktree",
            json!([{ "new": 18 }, { "new": 21 }]),
        ),
    ];
    for (id, read, lines) in cases {
        let apply = |context: Option<u32>| {
            let (r, mut s) = opened_with(repo());
            let mut diff_params = json!({ "path": PATH });
            let mut params = json!({ "path": PATH, "lines": lines });
            if let Some(context) = context {
                diff_params["context"] = json!(context);
                params["context"] = json!(context);
            }
            let diff = run(&r, &mut s, read, diff_params);
            params["digest"] = diff["files"][0]["digest"].clone();

            // The digest of this context with another context: stale, nothing written.
            let before = state(&r, &mut s);
            let mut other = params.clone();
            other["context"] = json!(match context {
                None | Some(3) => 7,
                Some(0) => 1,
                Some(c) => c - 1,
            });
            let err = r.run(id, &mut s, other).unwrap_err();
            assert!(matches!(err, EngineError::StaleDiff { .. }), "{id}: {err}");
            assert_eq!(state(&r, &mut s), before);

            if id == "worktree.discard_lines" {
                let err = r.run(id, &mut s, params.clone()).unwrap_err();
                assert!(
                    matches!(err, EngineError::ConfirmRequired { .. }),
                    "{id}: {err}"
                );
                assert_eq!(state(&r, &mut s), before);
                params["confirm"] = json!(true);
            }
            let out = run(&r, &mut s, id, params);
            let after = state(&r, &mut s);
            assert_ne!(after, before, "{id}");
            if id == "worktree.discard_lines" {
                assert!(out["backup"].as_str().unwrap().contains("backup/discard-"));
                run(&r, &mut s, "edit.undo", json!({}));
                assert_eq!(state(&r, &mut s), before, "undo");
                run(&r, &mut s, "edit.redo", json!({}));
                assert_eq!(state(&r, &mut s), after, "redo");
            }
            (after, out["backup"].clone())
        };
        let expected = apply(None);
        for context in [0, 1, 3, 10, 100_000] {
            assert_eq!(apply(Some(context)), expected, "{id} context {context}");
        }
    }
}
