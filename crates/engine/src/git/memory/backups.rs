//! `backup.list` and `backup.delete` on the [`MemoryBackend`] (S68).
//!
//! The backups live in several collections (index, commit, worktree, clean, line backups and
//! the counter of the ignore backups): the list gathers them by name. Index, line and ignore
//! backups have no commit here: their id is a fake one derived from the name, stable between
//! calls, and their date 0. A deleted backup is only marked ([`MemoryBackend::deleted_backups`]):
//! the collections keep it, so the counters that number new names never give a name twice;
//! the list and [`MemoryBackend::resolve`] no longer see it.

use super::{HEADS, MemoryBackend, REMOTES, TAGS};
use crate::EngineError;
use crate::git::{BACKUP_PREFIX, BackupInfo, is_backup_ref, sort_backups};
use project_domain::Oid;
use std::collections::BTreeSet;

/// A backup before the details are added: name, id, commit to read (if any), stash-like.
struct Raw {
    name: String,
    id: Oid,
    stash_like: bool,
}

impl MemoryBackend {
    /// The fake, stable id of a backup that has no commit in memory.
    fn named_oid(name: &str) -> Oid {
        // FNV-1a: the same name always gives the same seed.
        let seed = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        });
        MemoryBackend::fake_oid(seed)
    }

    /// Every backup not deleted, by name (the first one wins if two collections used the same
    /// name).
    fn raw_backups(&self) -> Vec<Raw> {
        let mut out: Vec<Raw> = Vec::new();
        let mut push = |name: &str, id: Oid, stash_like: bool| {
            if !self.deleted_backups.contains(name) && out.iter().all(|r| r.name != name) {
                out.push(Raw {
                    name: name.to_owned(),
                    id,
                    stash_like,
                });
            }
        };
        for (name, _) in &self.backups {
            push(name, Self::named_oid(name), false);
        }
        for (name, id) in &self.commit_backups {
            push(name, *id, self.dropped_stashes.contains_key(id));
        }
        for backup in &self.worktree_backups {
            push(&backup.name, backup.stash, backup.base.is_some());
        }
        for backup in &self.clean_backups {
            push(&backup.name, backup.commit, false);
        }
        for (name, _, _) in &self.line_backups {
            push(name, Self::named_oid(name), false);
        }
        for n in 1..=self.ignore_backups {
            let name = format!("{BACKUP_PREFIX}ignore-{n}");
            push(&name, Self::named_oid(&name), false);
        }
        out
    }

    /// [`GitRead::backups`](crate::GitRead::backups).
    pub(super) fn list_backups(&self) -> Vec<BackupInfo> {
        let starts = self
            .refs
            .iter()
            .filter(|(name, _)| [HEADS, TAGS, REMOTES].iter().any(|p| name.starts_with(p)))
            .map(|(_, entry)| entry.target);
        let held: BTreeSet<Oid> = self.reachable_from(starts);
        // A tag object is held only by a tag that still points to it: otherwise its message
        // and signature are lost with the backup, even if its commit is on a branch.
        let tag_objects_held: BTreeSet<Oid> = self
            .refs
            .iter()
            .filter(|(name, _)| name.starts_with(TAGS))
            .filter_map(|(_, entry)| entry.tag_object)
            .collect();
        let mut list: Vec<BackupInfo> = self
            .raw_backups()
            .into_iter()
            .map(|raw| {
                // A tag object (backup of `tag.delete`) is read through its commit.
                let commit_id = self.tag_objects.get(&raw.id).copied().unwrap_or(raw.id);
                let commit = self.commits.get(&commit_id);
                BackupInfo::new(
                    raw.name,
                    raw.id,
                    commit.map_or(0, |c| c.committer.time),
                    commit.map_or_else(String::new, |c| c.summary.clone()),
                    if commit_id == raw.id {
                        held.contains(&commit_id)
                    } else {
                        tag_objects_held.contains(&raw.id)
                    },
                    raw.stash_like,
                )
            })
            .collect();
        sort_backups(&mut list);
        list
    }

    /// [`GitRefs::delete_backups`](crate::GitRefs::delete_backups): all checked first, then all
    /// marked deleted.
    pub(super) fn remove_backups(&mut self, refs: &[(String, Oid)]) -> Result<(), EngineError> {
        let current = self.raw_backups();
        for (name, expected) in refs {
            if !is_backup_ref(name) {
                return Err(EngineError::NotAllowed(msg!(
                    "engine-backup-not-a-backup",
                    name = name
                )));
            }
            match current.iter().find(|r| r.name == *name) {
                Some(raw) if raw.id == *expected => {}
                Some(raw) => {
                    return Err(EngineError::NotAllowed(msg!(
                        "engine-backup-moved",
                        name = name,
                        expected = expected.short(),
                        now = raw.id.short()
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
        self.deleted_backups
            .extend(refs.iter().map(|(name, _)| name.clone()));
        Ok(())
    }
}
