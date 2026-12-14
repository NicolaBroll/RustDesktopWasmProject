//! `backup.list` and `backup.delete` on the [`CliBackend`] (S68, `impl-docs/git/backup.md`).
//!
//! List: one `for-each-ref` on `refs/project/backup/` (name, object, type, symbolic target,
//! peeled object, date, subject, parents; symbolic refs left out), then which commits are
//! reachable from a branch, tag or remote branch: `git --no-replace-objects rev-list --not
//! --branches --tags --remotes --not --end-of-options <ids>` prints the commits that are
//! **not**, so an id missing from the output is held elsewhere (ids in groups, so the command
//! line stays short on Windows too). Stash shape: the parents of the second and third parents
//! of the commits with two or three parents, with their subjects (`rev-list --no-walk
//! --format`).
//!
//! Delete: one `update-ref -z --stdin` transaction, `start`, then `option no-deref` + `delete
//! <ref> <old>` per backup, `commit`: git checks each old value under the ref's lock, so a ref
//! moved since the list makes the whole transaction fail and nothing is deleted (`start` and
//! `commit` exist since git 2.28). `no-deref`: a symbolic ref would otherwise delete its
//! target.

use super::CliBackend;
use crate::command::failure;
use project_domain::Oid;
use project_engine::{
    BACKUP_PREFIX, BackupInfo, EngineError, REBASE_RECORD, RebaseRecord, SQUASH_RECORD,
    SquashRecord, is_backup_ref, sort_backups, stash_shaped,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Ids per `rev-list` command line: 41 characters each, well below the 32767 of Windows.
const IDS_PER_CALL: usize = 400;

/// A line of `for-each-ref`.
struct Listed {
    name: String,
    id: Oid,
    /// The commit to check (the object, or the peeled one of a tag object), if any.
    commit: Option<Oid>,
    /// The object is a tag object (the backup of an annotated tag).
    tag_object: bool,
    date: i64,
    subject: String,
    parents: Vec<Oid>,
}

impl CliBackend {
    /// The backup refs, not symbolic.
    fn listed_backups(&self) -> Result<Vec<Listed>, EngineError> {
        let out = self.run(&[
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(objecttype)%00%(symref)%00%(*objectname)%00%(*objecttype)%00%(creatordate:unix)%00%(parent)%00%(subject)",
            BACKUP_PREFIX,
        ])?;
        let mut list = Vec::new();
        for line in out.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            let fields: Vec<&[u8]> = line.splitn(9, |&b| b == 0).collect();
            let [
                name,
                id,
                kind,
                symref,
                peeled,
                peeled_kind,
                date,
                parents,
                subject,
            ] = fields[..]
            else {
                return Err(EngineError::GitWithReason {
                    command: "for-each-ref".to_owned(),
                    reason: msg!(
                        "engine-git-unexpected-output",
                        output = String::from_utf8_lossy(line)
                    ),
                });
            };
            // A name that is not UTF-8 cannot be named back to `backup.delete` (nor shown as
            // it is): left out, so it never stops the others from being listed or deleted.
            let Ok(name) = std::str::from_utf8(name) else {
                continue;
            };
            if !symref.is_empty() {
                continue;
            }
            let id = Oid::from_hex(id)?;
            let commit = match (kind, peeled_kind) {
                (b"commit", _) => Some(id),
                (b"tag", b"commit") => Some(Oid::from_hex(peeled)?),
                _ => None,
            };
            let parents = parents
                .split(|&b| b == b' ')
                .filter(|p| !p.is_empty())
                .map(Oid::from_hex)
                .collect::<Result<Vec<_>, _>>()?;
            list.push(Listed {
                tag_object: kind == b"tag",
                name: name.to_owned(),
                id,
                commit,
                date: std::str::from_utf8(date)
                    .ok()
                    .and_then(|d| d.trim().parse().ok())
                    .unwrap_or(0),
                subject: String::from_utf8_lossy(subject).into_owned(),
                parents: if kind == b"commit" {
                    parents
                } else {
                    Vec::new()
                },
            });
        }
        Ok(list)
    }

    /// The commits of `ids` **not** reachable from any branch, tag or remote branch.
    pub(super) fn not_held(&self, ids: &BTreeSet<Oid>) -> Result<BTreeSet<Oid>, EngineError> {
        let hex: Vec<String> = ids.iter().map(Oid::to_string).collect();
        let mut out = BTreeSet::new();
        for chunk in hex.chunks(IDS_PER_CALL) {
            let mut args = vec![
                "--no-replace-objects",
                "rev-list",
                "--not",
                "--branches",
                "--tags",
                "--remotes",
                "--not",
                "--end-of-options",
            ];
            args.extend(chunk.iter().map(String::as_str));
            for line in self.run(&args)?.split(|&b| b == b'\n') {
                if !line.is_empty() {
                    let id = Oid::from_hex(line.trim_ascii())?;
                    if ids.contains(&id) {
                        out.insert(id);
                    }
                }
            }
        }
        Ok(out)
    }

    /// The objects the tags point to (`refs/tags/`).
    fn tag_objects(&self) -> Result<BTreeSet<Oid>, EngineError> {
        let out = self.run(&["for-each-ref", "--format=%(objectname)", "refs/tags/"])?;
        out.split(|&b| b == b'\n')
            .filter(|l| !l.is_empty())
            .map(|l| Ok(Oid::from_hex(l.trim_ascii())?))
            .collect()
    }

    /// The parents and subject of each of `ids` (`rev-list --no-walk --format`), commits only.
    pub(super) fn commits_of(
        &self,
        ids: &BTreeSet<Oid>,
    ) -> Result<BTreeMap<Oid, (Vec<Oid>, String)>, EngineError> {
        let ids: Vec<String> = ids.iter().map(Oid::to_string).collect();
        let mut out = BTreeMap::new();
        for chunk in ids.chunks(IDS_PER_CALL) {
            let mut args = vec![
                "--no-replace-objects",
                "rev-list",
                "--no-walk",
                "--format=%H%x00%P%x00%s",
                "--end-of-options",
            ];
            args.extend(chunk.iter().map(String::as_str));
            // `commit <id>` header lines (no `--no-commit-header` before git 2.33), then ours.
            for line in self.run(&args)?.split(|&b| b == b'\n') {
                let fields: Vec<&[u8]> = line.splitn(3, |&b| b == 0).collect();
                let [id, parents, subject] = fields[..] else {
                    continue;
                };
                let parents = parents
                    .split(|&b| b == b' ')
                    .filter(|p| !p.is_empty())
                    .map(Oid::from_hex)
                    .collect::<Result<Vec<_>, _>>()?;
                out.insert(
                    Oid::from_hex(id)?,
                    (parents, String::from_utf8_lossy(subject).into_owned()),
                );
            }
        }
        Ok(out)
    }

    /// [`GitRead::backups`](project_engine::GitRead::backups).
    pub(super) fn list_backups(&self) -> Result<Vec<BackupInfo>, EngineError> {
        let listed = self.listed_backups()?;
        let commits: BTreeSet<Oid> = listed.iter().filter_map(|b| b.commit).collect();
        let not_held = self.not_held(&commits)?;
        // The second and third parents of the commits that may be stashes.
        let sides: BTreeSet<Oid> = listed
            .iter()
            .filter(|b| (2..=3).contains(&b.parents.len()))
            .flat_map(|b| b.parents[1..].iter().copied())
            .collect();
        let sides = self.commits_of(&sides)?;
        // A tag object is held only by a tag that points to it: its message and signature are
        // lost with the backup even if its commit is on a branch.
        let tags_held = if listed.iter().any(|b| b.tag_object) {
            self.tag_objects()?
        } else {
            BTreeSet::new()
        };
        let mut list: Vec<BackupInfo> = listed
            .into_iter()
            .map(|b| {
                let held = if b.tag_object {
                    tags_held.contains(&b.id)
                } else {
                    b.commit.is_some_and(|c| !not_held.contains(&c))
                };
                let stash_like = stash_shaped(&b.parents, |p| sides.get(p).cloned());
                BackupInfo::new(b.name, b.id, b.date, b.subject, held, stash_like)
            })
            .collect();
        sort_backups(&mut list);
        Ok(list)
    }

    /// [`GitRead::operation_backups`](project_engine::GitRead::operation_backups): the
    /// rebase and squash records of the common git dir (the main worktree) and of every
    /// `<common>/worktrees/<id>/` (the linked ones), read as files (no git call per worktree).
    /// A record that exists but cannot be read or parsed is an error naming it.
    pub(super) fn backups_of_operations(&self) -> Result<BTreeSet<String>, EngineError> {
        let common = self.common_dir()?;
        let mut dirs = vec![common.clone()];
        match std::fs::read_dir(common.join("worktrees")) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry.map_err(|e| unreadable(&common.join("worktrees"), &e))?;
                    if entry.path().is_dir() {
                        dirs.push(entry.path());
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(unreadable(&common.join("worktrees"), &e)),
        }
        let mut out = BTreeSet::new();
        for dir in dirs {
            let rebase = dir.join("rebase-merge").join(REBASE_RECORD);
            if let Some(bytes) = read_record(&rebase)? {
                let record =
                    RebaseRecord::from_bytes(&bytes).ok_or_else(|| invalid_record(&rebase))?;
                out.insert(record.backup);
            }
            let squash = dir.join(SQUASH_RECORD);
            if let Some(bytes) = read_record(&squash)? {
                let record =
                    SquashRecord::from_bytes(&bytes).ok_or_else(|| invalid_record(&squash))?;
                out.insert(record.backup);
            }
        }
        Ok(out)
    }

    /// [`GitRefs::delete_backups`](project_engine::GitRefs::delete_backups).
    pub(super) fn remove_backups(&mut self, refs: &[(String, Oid)]) -> Result<(), EngineError> {
        if let Some((name, _)) = refs.iter().find(|(name, _)| !is_backup_ref(name)) {
            return Err(EngineError::NotAllowed(msg!(
                "engine-backup-not-a-backup",
                name = name.escape_debug()
            )));
        }
        if refs.is_empty() {
            return Ok(());
        }
        let mut input = Vec::new();
        let mut push = |fields: &[&str]| {
            for f in fields {
                input.extend_from_slice(f.as_bytes());
                input.push(0);
            }
        };
        push(&["start"]);
        for (name, expected) in refs {
            push(&["option no-deref"]);
            push(&[&format!("delete {name}"), &expected.to_string()]);
        }
        push(&["commit"]);
        let args = ["update-ref", "-z", "--stdin"];
        let out = self
            .git
            .output_with_input(Some(&self.workdir), &args, &input)?;
        if out.status.success() {
            // Git said yes: the refs must really be gone (checklist: verify after writing).
            let left: Vec<String> = self
                .listed_backups()?
                .into_iter()
                .filter(|b| refs.iter().any(|(name, _)| *name == b.name))
                .map(|b| format!("`{}`", b.name))
                .collect();
            if !left.is_empty() {
                return Err(EngineError::GitWithReason {
                    command: "update-ref".to_owned(),
                    reason: msg!("engine-backup-still-there", refs = left.join(", ")),
                });
            }
            return Ok(());
        }
        // Which ref is no longer as listed? Otherwise git's error (a hook, a lock...).
        for (name, expected) in refs {
            match self.ref_value(name)? {
                Some(now) if now == *expected => {}
                Some(now) => {
                    return Err(EngineError::NotAllowed(msg!(
                        "engine-backup-moved",
                        name = name,
                        expected = expected.short(),
                        now = now.short()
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
        Err(failure(&args, &out))
    }
}

/// The bytes of the record at `path`, `None` if there is none.
fn read_record(path: &Path) -> Result<Option<Vec<u8>>, EngineError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(unreadable(path, &e)),
    }
}

fn unreadable(path: &Path, error: &std::io::Error) -> EngineError {
    EngineError::NotAllowed(msg!(
        "engine-backup-record-unreadable",
        path = path.to_string_lossy(),
        error = error.to_string()
    ))
}

fn invalid_record(path: &Path) -> EngineError {
    EngineError::NotAllowed(msg!(
        "engine-backup-record-unreadable",
        path = path.to_string_lossy(),
        error = "not a valid record"
    ))
}
