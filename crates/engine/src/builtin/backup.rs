//! Commands of the backups (S68, `impl-docs/git/backup.md`): `backup.list` and
//! `backup.delete`. Types and name parsing in `git/backups.rs`.
//!
//! Recovering a backup needs no command of its own: `branch.create` at its id,
//! `commit.checkout`, `diff.range`, and `stash.apply {"rev"}` for the stash-like ones.
//! `backup.delete` is the one command that removes a backup instead of saving one: it does not
//! go into the journal (it moves no branch nor HEAD, a new entry would clear the redo, and its
//! undo could not be promised: the objects stay only until git's gc).

use super::{Out, reread, to_json};
use crate::{BackupInfo, BackupRef, EngineError, Journal, Message, Session, is_backup_ref};
use project_domain::Oid;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

const DELETE: &str = "backup.delete";

/// Result of `backup.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupListResult {
    /// The backups, newest first.
    pub backups: Vec<BackupInfo>,
}

/// Parameters of `backup.list`.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ListParams {}

/// Parameters of `backup.delete`: exactly one of `refs` and `older_than_days`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupDeleteParams {
    /// The backups to delete, each with the id seen in `backup.list`: a ref that no longer
    /// has that id is refused (nothing is deleted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refs: Option<Vec<BackupRef>>,
    /// Delete every backup created more than this many days ago (at least 1); those named by
    /// the journal are kept (`kept`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub older_than_days: Option<u64>,
    /// Always required: without it, [`EngineError::ConfirmRequired`] says what would be lost.
    #[serde(default)]
    pub confirm: bool,
}

/// Result of `backup.delete`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupDeleteResult {
    /// The deleted refs with the id they had: the objects stay until git's gc, so for a while
    /// `branch.create` at that id still works.
    pub deleted: Vec<BackupRef>,
    /// With `older_than_days`: the old enough backups kept because the journal names them.
    pub kept: Vec<BackupRef>,
    /// What happened to the objects (the same for every call).
    pub note: Message,
    /// The list re-read after the delete (`backup.list`), `None` if reading failed.
    pub backups: Option<Vec<BackupInfo>>,
    /// The error of that read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backups_error: Option<String>,
}

/// The backups with `in_journal` filled in from the journal.
fn listed(repo: &dyn crate::GitBackend, journal: &Journal) -> Result<Vec<BackupInfo>, EngineError> {
    let named = journal.backup_refs();
    let mut list = repo.backups()?;
    for backup in &mut list {
        backup.in_journal = named.contains(&backup.name);
    }
    Ok(list)
}

/// The backup refs under `refs/project/backup/`, newest first: `{"backups": [{"ref", "id",
/// "kind", "created", "subject", "held_elsewhere", "in_journal", "stash_like"}]}` (see
/// [`BackupInfo`]). Reads the journal (`in_journal`): not a reader command.
pub(super) fn backup_list(s: &mut Session, ListParams {}: ListParams) -> Out {
    let (repo, journal) = s.repo_and_journal()?;
    let list = listed(repo, journal)?;
    Ok(to_json(BackupListResult { backups: list }))
}

fn invalid(reason: Message) -> EngineError {
    EngineError::InvalidParams { id: DELETE, reason }
}

/// The full id `hex` (40 or 64 hexadecimal digits).
fn full_id(hex: &str) -> Result<Oid, EngineError> {
    let full = hex.len() == Oid::HEX_LEN && hex.bytes().all(|b| b.is_ascii_hexdigit());
    full.then(|| hex.to_ascii_lowercase().parse::<Oid>().ok())
        .flatten()
        .ok_or_else(|| {
            invalid(msg!(
                "engine-backup-id-hex",
                len = Oid::HEX_LEN,
                value = hex.escape_debug()
            ))
        })
}

/// Seconds since 1970 now.
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// One line per backup for the confirmation: name, kind, subject, and whether the commit is
/// only there.
fn describe(list: &[&BackupInfo]) -> String {
    list.iter()
        .map(|b| {
            format!(
                "`{}` ({}{}{})",
                b.name,
                b.kind.as_str(),
                if b.subject.is_empty() { "" } else { ", " },
                b.subject
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Deletes backup refs (see [`BackupDeleteParams`]): only under `refs/project/backup/`, each
/// with its expected id in one transaction (all or nothing), never one the journal names.
/// `confirm` is always required when something would be deleted.
///
/// Result: [`BackupDeleteResult`].
pub(super) fn backup_delete(
    s: &mut Session,
    BackupDeleteParams {
        refs,
        older_than_days,
        confirm,
    }: BackupDeleteParams,
) -> Out {
    // The parameters first: nothing read, nothing written.
    let wanted = match (refs, older_than_days) {
        (Some(refs), None) => {
            if refs.is_empty() {
                return Err(invalid(msg!("engine-backup-refs-empty")));
            }
            let mut seen = BTreeSet::new();
            let mut wanted = Vec::new();
            for r in refs {
                if !is_backup_ref(&r.name) {
                    return Err(EngineError::NotAllowed(msg!(
                        "engine-backup-not-a-backup",
                        name = r.name.escape_debug()
                    )));
                }
                if !seen.insert(r.name.clone()) {
                    return Err(invalid(msg!("engine-backup-refs-duplicate", name = r.name)));
                }
                wanted.push((r.name, full_id(&r.id)?));
            }
            Some(wanted)
        }
        (None, Some(days)) if days >= 1 => None,
        (None, Some(days)) => return Err(invalid(msg!("engine-backup-days", value = days))),
        _ => return Err(invalid(msg!("engine-backup-selector"))),
    };

    let (repo, journal) = s.repo_and_journal()?;
    let in_journal = journal.backup_refs();
    let list = listed(repo, journal)?;
    let (chosen, kept): (Vec<&BackupInfo>, Vec<&BackupInfo>) = match &wanted {
        Some(wanted) => {
            let named: Vec<&str> = wanted
                .iter()
                .filter(|(name, _)| in_journal.contains(name))
                .map(|(name, _)| name.as_str())
                .collect();
            if !named.is_empty() {
                return Err(EngineError::NotAllowed(msg!(
                    "engine-backup-in-journal",
                    refs = named
                        .iter()
                        .map(|n| format!("`{n}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )));
            }
            let mut chosen = Vec::new();
            for (name, expected) in wanted {
                match list.iter().find(|b| b.name == *name) {
                    Some(b) if b.id == *expected => chosen.push(b),
                    Some(b) => {
                        return Err(EngineError::NotAllowed(msg!(
                            "engine-backup-moved",
                            name = name,
                            expected = expected.short(),
                            now = b.id.short()
                        )));
                    }
                    None => {
                        return Err(EngineError::NotAllowed(msg!(
                            "engine-backup-gone",
                            name = name,
                            expected = expected.short()
                        )));
                    }
                }
            }
            (chosen, Vec::new())
        }
        None => {
            let days = older_than_days.expect("checked above");
            let cutoff = now()
                .saturating_sub(i64::try_from(days.saturating_mul(86_400)).unwrap_or(i64::MAX));
            list.iter()
                .filter(|b| b.created < cutoff)
                .partition(|b| !b.in_journal)
        }
    };
    let to_ref = |b: &&BackupInfo| BackupRef {
        name: b.name.clone(),
        id: b.id.to_string(),
    };
    let kept: Vec<BackupRef> = kept.iter().map(to_ref).collect();
    if chosen.is_empty() {
        // Only with `older_than_days`: nothing to lose, nothing written.
        return Ok(to_json(BackupDeleteResult {
            deleted: Vec::new(),
            kept,
            note: msg!("engine-backup-deleted-note", n = 0),
            backups: Some(list.clone()),
            backups_error: None,
        }));
    }
    if !confirm {
        let lost = chosen.iter().filter(|b| !b.held_elsewhere).count();
        return Err(EngineError::ConfirmRequired {
            command: DELETE,
            reason: msg!(
                "engine-backup-delete-confirm",
                n = chosen.len(),
                lost = lost,
                refs = describe(&chosen),
                kept = kept.len()
            ),
            expected: None,
        });
    }
    let pairs: Vec<(String, Oid)> = chosen.iter().map(|b| (b.name.clone(), b.id)).collect();
    repo.delete_backups(&pairs)?;
    let deleted: Vec<BackupRef> = chosen.iter().map(to_ref).collect();
    let (backups, backups_error) = reread(listed(repo, journal));
    Ok(to_json(BackupDeleteResult {
        note: msg!("engine-backup-deleted-note", n = deleted.len()),
        deleted,
        kept,
        backups,
        backups_error,
    }))
}

#[cfg(test)]
mod tests {
    use crate::builtin::snapshot_tests::{run, sample};
    use crate::{EngineError, Registry, Session};
    use serde_json::{Value, json};

    fn list(r: &Registry, s: &mut Session) -> Vec<Value> {
        run(r, s, "backup.list", json!({}))["backups"]
            .as_array()
            .unwrap()
            .clone()
    }

    fn find<'a>(list: &'a [Value], name: &str) -> &'a Value {
        list.iter()
            .find(|b| b["ref"] == name)
            .unwrap_or_else(|| panic!("{name} not in {list:?}"))
    }

    fn key(result: Result<Value, EngineError>) -> String {
        match result {
            Err(EngineError::NotAllowed(m)) => m.key().to_owned(),
            Err(EngineError::InvalidParams { reason, .. }) => reason.key().to_owned(),
            Err(EngineError::ConfirmRequired { reason, .. }) => reason.key().to_owned(),
            other => panic!("unexpected {other:?}"),
        }
    }

    /// The sample with an index backup (stage of the `MM` README, not in the journal) and a
    /// discard backup (in the journal).
    fn with_backups() -> (Registry, Session) {
        let (r, mut s) = sample();
        run(&r, &mut s, "index.stage", json!({ "paths": ["README.md"] }));
        run(
            &r,
            &mut s,
            "worktree.discard",
            json!({ "paths": ["src/lib.rs"], "confirm": true }),
        );
        (r, s)
    }

    #[test]
    fn list_has_kind_journal_and_stash_shape() {
        let (r, mut s) = with_backups();
        let list = list(&r, &mut s);
        assert_eq!(list.len(), 2, "{list:?}");
        let index = find(&list, "refs/project/backup/index-1");
        assert_eq!(index["kind"], "index");
        assert_eq!(index["in_journal"], false);
        assert_eq!(index["stash_like"], false);
        assert_eq!(index["held_elsewhere"], false);
        let discard = find(&list, "refs/project/backup/discard-1");
        assert_eq!(discard["kind"], "discard");
        assert_eq!(discard["in_journal"], true);
        assert_eq!(discard["stash_like"], true);
    }

    #[test]
    fn held_elsewhere_once_a_branch_has_the_commit() {
        let (r, mut s) = sample();
        run(
            &r,
            &mut s,
            "commit.create",
            json!({ "message": "Amended", "amend": true }),
        );
        let amend = list(&r, &mut s)
            .into_iter()
            .find(|b| b["kind"] == "amend")
            .unwrap();
        assert_eq!(amend["held_elsewhere"], false);
        assert_eq!(amend["in_journal"], true);
        assert!(amend["created"].as_i64().unwrap() > 0, "the commit date");
        assert!(!amend["subject"].as_str().unwrap().is_empty());
        run(
            &r,
            &mut s,
            "branch.create",
            json!({ "name": "keep", "start": amend["id"] }),
        );
        let amend = list(&r, &mut s)
            .into_iter()
            .find(|b| b["kind"] == "amend")
            .unwrap();
        assert_eq!(amend["held_elsewhere"], true);
    }

    #[test]
    fn delete_by_name_needs_confirm_and_the_id_seen() {
        let (r, mut s) = with_backups();
        let index = find(&list(&r, &mut s), "refs/project/backup/index-1").clone();
        let entry = json!({ "ref": index["ref"], "id": index["id"] });
        let refs = json!([entry]);
        let without = r.run("backup.delete", &mut s, json!({ "refs": refs }));
        assert_eq!(key(without), "engine-backup-delete-confirm");
        assert_eq!(list(&r, &mut s).len(), 2, "nothing deleted");

        let out = run(
            &r,
            &mut s,
            "backup.delete",
            json!({ "refs": refs, "confirm": true }),
        );
        assert_eq!(out["deleted"], json!([entry]));
        assert_eq!(out["kept"], json!([]));
        assert_eq!(out["note"]["key"], "engine-backup-deleted-note");
        assert_eq!(out["backups"].as_array().unwrap().len(), 1);
        assert_eq!(list(&r, &mut s).len(), 1);
        // Already gone: refused, nothing else touched.
        let again = r.run(
            "backup.delete",
            &mut s,
            json!({ "refs": refs, "confirm": true }),
        );
        assert_eq!(key(again), "engine-backup-gone");
    }

    #[test]
    fn a_ref_with_another_id_than_the_one_seen_is_refused() {
        let (r, mut s) = with_backups();
        let discard = find(&list(&r, &mut s), "refs/project/backup/discard-1").clone();
        let result = r.run(
            "backup.delete",
            &mut s,
            json!({ "refs": [{ "ref": "refs/project/backup/index-1", "id": discard["id"] }], "confirm": true }),
        );
        assert_eq!(key(result), "engine-backup-moved");
        assert_eq!(list(&r, &mut s).len(), 2);
    }

    #[test]
    fn journal_backups_are_refused_by_name_and_kept_by_age() {
        let (r, mut s) = with_backups();
        let discard = find(&list(&r, &mut s), "refs/project/backup/discard-1").clone();
        let result = r.run(
            "backup.delete",
            &mut s,
            json!({ "refs": [{ "ref": discard["ref"], "id": discard["id"] }], "confirm": true }),
        );
        assert_eq!(key(result), "engine-backup-in-journal");

        // The memory backups have no time in the name: their date (0 without a commit) is old.
        let without = r.run("backup.delete", &mut s, json!({ "older_than_days": 30 }));
        assert_eq!(key(without), "engine-backup-delete-confirm");
        let out = run(
            &r,
            &mut s,
            "backup.delete",
            json!({ "older_than_days": 30, "confirm": true }),
        );
        let names = |v: &Value| -> Vec<String> {
            v.as_array()
                .unwrap()
                .iter()
                .map(|b| b["ref"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(names(&out["deleted"]), ["refs/project/backup/index-1"]);
        assert_eq!(names(&out["kept"]), ["refs/project/backup/discard-1"]);
        // Nothing left to delete: no confirmation needed, nothing written.
        let out = run(
            &r,
            &mut s,
            "backup.delete",
            json!({ "older_than_days": 30 }),
        );
        assert_eq!(out["deleted"], json!([]));
        assert_eq!(names(&out["kept"]), ["refs/project/backup/discard-1"]);
        // The undo still finds its backup.
        run(&r, &mut s, "edit.undo", json!({}));
    }

    #[test]
    fn recent_backups_are_not_old_enough() {
        let (r, mut s) = sample();
        run(
            &r,
            &mut s,
            "commit.create",
            json!({ "message": "Amended", "amend": true }),
        );
        // The amended commit has the sample's date (2024): give a long enough window.
        let out = run(
            &r,
            &mut s,
            "backup.delete",
            json!({ "older_than_days": 100_000 }),
        );
        assert_eq!(out["deleted"], json!([]));
        assert_eq!(out["kept"], json!([]));
    }

    #[test]
    fn names_outside_the_namespace_and_bad_parameters_are_refused() {
        let (r, mut s) = with_backups();
        let id = find(&list(&r, &mut s), "refs/project/backup/index-1")["id"].clone();
        for name in [
            "refs/heads/main",
            "refs/project/backup/../heads/main",
            "refs/project/backup/",
            "main",
            "refs/project/backupx",
        ] {
            let result = r.run(
                "backup.delete",
                &mut s,
                json!({ "refs": [{ "ref": name, "id": id }], "confirm": true }),
            );
            assert_eq!(key(result), "engine-backup-not-a-backup", "{name}");
        }
        let one = json!({ "ref": "refs/project/backup/index-1", "id": id });
        for (params, expected) in [
            (json!({ "confirm": true }), "engine-backup-selector"),
            (
                json!({ "refs": [one], "older_than_days": 3, "confirm": true }),
                "engine-backup-selector",
            ),
            (
                json!({ "older_than_days": 0, "confirm": true }),
                "engine-backup-days",
            ),
            (
                json!({ "refs": [], "confirm": true }),
                "engine-backup-refs-empty",
            ),
            (
                json!({ "refs": [one, one], "confirm": true }),
                "engine-backup-refs-duplicate",
            ),
            (
                json!({ "refs": [{ "ref": "refs/project/backup/index-1", "id": "abc" }], "confirm": true }),
                "engine-backup-id-hex",
            ),
        ] {
            assert_eq!(
                key(r.run("backup.delete", &mut s, params.clone())),
                expected,
                "{params}"
            );
        }
        assert!(matches!(
            r.run(
                "backup.delete",
                &mut s,
                json!({ "refs": [{ "ref": "refs/project/backup/index-1" }], "confirm": true })
            ),
            Err(EngineError::InvalidParams { .. })
        ));
        assert!(matches!(
            r.run("backup.list", &mut s, json!({ "x": 1 })),
            Err(EngineError::InvalidParams { .. })
        ));
        assert_eq!(list(&r, &mut s).len(), 2, "nothing deleted");
    }

    #[test]
    fn a_stash_like_backup_is_applied_by_rev() {
        let (r, mut s) = with_backups();
        let discard = find(&list(&r, &mut s), "refs/project/backup/discard-1").clone();
        let status = |r: &Registry, s: &mut Session| run(r, s, "repo.status", json!({}));
        let before = status(&r, &mut s);
        assert!(
            !before["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["path"] == "src/lib.rs"),
            "discarded"
        );
        for (params, expected) in [
            (
                json!({ "rev": discard["id"], "index": 1 }),
                "engine-stash-rev-alone",
            ),
            (
                json!({ "rev": discard["id"], "expected": discard["id"] }),
                "engine-stash-rev-alone",
            ),
            (json!({ "rev": "abc" }), "engine-stash-expected-hex"),
        ] {
            assert_eq!(key(r.run("stash.apply", &mut s, params)), expected);
        }
        assert_eq!(
            key(r.run("stash.pop", &mut s, json!({ "rev": discard["id"] }))),
            "engine-stash-rev-alone"
        );
        let index = find(&list(&r, &mut s), "refs/project/backup/index-1").clone();
        assert_eq!(
            key(r.run("stash.apply", &mut s, json!({ "rev": index["id"] }))),
            "engine-stash-not-stash-like"
        );

        let out = run(&r, &mut s, "stash.apply", json!({ "rev": discard["id"] }));
        assert_eq!(out["conflicts"], json!([]));
        assert_eq!(out["dropped"], false);
        assert_eq!(out["stash"]["id"], discard["id"]);
        assert!(
            out["status"]["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["path"] == "src/lib.rs"),
            "{out}"
        );
        // Again: the file now has local changes, never overwritten.
        assert_eq!(
            key(r.run("stash.apply", &mut s, json!({ "rev": discard["id"] }))),
            "engine-stash-blocked"
        );
    }
}
