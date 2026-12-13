//! Files at a revision on the [`MemoryBackend`] (S69): `repo.tree`, `file.show`, `file.restore`,
//! with the checks shared with the `CliBackend` ([`restore_source`], [`restore_local_state`],
//! [`check_same_restore_plan`]).
//!
//! The trees are flat ([`MemoryBackend::tree_at`]): a folder is any prefix `<path>/` of a file,
//! with a fake id. There are no filters, links or executable bits in the worktree: the bytes
//! written are the blob's, and the mode of a file already tracked is kept. The backup is
//! `refs/project/backup/discard-<n>` in [`MemoryBackend::line_backups`] (numbered with the
//! other discard backups), with the blob of the old bytes; [`MemoryBackend::fail_line_backups`]
//! makes it fail.

use super::write::entry_order;
use super::{MemoryBackend, content_oid};
use crate::EngineError;
use crate::git::{
    BACKUP_PREFIX, FileRestoreOutcome, FileRestorePlan, GitRead, TreeEntry,
    check_same_restore_plan, restore_local_state, restore_source,
};
use project_domain::{EntryKind, Oid, RepoPath};
use std::collections::BTreeMap;

const DIR_MODE: u32 = 0o040000;

impl MemoryBackend {
    /// A fake id for the folder `path` of commit `rev`.
    fn dir_oid(rev: &Oid, path: &[u8]) -> Oid {
        let mut seed = b"tree\0".to_vec();
        seed.extend_from_slice(rev.as_bytes());
        seed.extend_from_slice(path);
        content_oid(&seed)
    }

    fn file_entry(&self, path: RepoPath, (mode, oid): (u32, Oid)) -> Option<TreeEntry> {
        let size = self.blobs.get(&oid).map(|b| b.len() as u64);
        TreeEntry::new(path, mode, oid, size)
    }

    /// [`GitRead::tree_entry`].
    pub(super) fn memory_tree_entry(
        &self,
        rev: &Oid,
        path: &RepoPath,
    ) -> Result<Option<TreeEntry>, EngineError> {
        let tree = self.tree_at(*rev);
        if let Some(entry) = tree.get(path) {
            return Ok(self.file_entry(path.clone(), *entry));
        }
        let mut prefix = path.as_bytes().to_vec();
        prefix.push(b'/');
        let is_dir = tree.keys().any(|p| p.as_bytes().starts_with(&prefix));
        Ok(is_dir
            .then(|| {
                TreeEntry::new(
                    path.clone(),
                    DIR_MODE,
                    Self::dir_oid(rev, path.as_bytes()),
                    None,
                )
            })
            .flatten())
    }

    /// [`GitRead::tree`].
    pub(super) fn memory_tree(
        &self,
        rev: &Oid,
        path: Option<&RepoPath>,
    ) -> Result<Vec<TreeEntry>, EngineError> {
        let prefix = path.map_or_else(Vec::new, |p| {
            let mut prefix = p.as_bytes().to_vec();
            prefix.push(b'/');
            prefix
        });
        let mut out: BTreeMap<Vec<u8>, TreeEntry> = BTreeMap::new();
        for (file, entry) in self.tree_at(*rev) {
            let Some(rest) = file.as_bytes().strip_prefix(prefix.as_slice()) else {
                continue;
            };
            match rest.iter().position(|&b| b == b'/') {
                Some(slash) => {
                    let dir = [prefix.as_slice(), &rest[..slash]].concat();
                    let oid = Self::dir_oid(rev, &dir);
                    out.entry(dir.clone()).or_insert_with(|| {
                        TreeEntry::new(RepoPath::from_bytes(dir), DIR_MODE, oid, None)
                            .expect("a folder mode")
                    });
                }
                None => {
                    if let Some(e) = self.file_entry(file.clone(), entry) {
                        out.insert(file.into_bytes(), e);
                    }
                }
            }
        }
        Ok(out.into_values().collect())
    }

    /// [`GitRead::blob_head`].
    pub(super) fn memory_blob_head(
        &self,
        oid: &Oid,
        max_bytes: u64,
    ) -> Result<Vec<u8>, EngineError> {
        let blob = self.blobs.get(oid).ok_or_else(|| EngineError::Git {
            command: "cat-file".to_owned(),
            stderr: format!("fatal: Not a valid object name {oid}"),
        })?;
        let n = blob
            .len()
            .min(usize::try_from(max_bytes).unwrap_or(usize::MAX));
        Ok(blob[..n].to_vec())
    }

    /// What is in the worktree at `path`: its bytes, `None` if nothing.
    fn on_disk(&self, path: &RepoPath) -> Option<Vec<u8>> {
        let untracked = self.entries.iter().any(|e| {
            e.path == *path && matches!(e.kind, EntryKind::Untracked | EntryKind::Ignored)
        });
        if untracked || !self.index_tree().contains_key(path) {
            return self.worktree.get(path).cloned();
        }
        self.worktree_bytes(path)
    }

    /// [`GitIndex::restore_file_plan`](crate::GitIndex::restore_file_plan).
    pub(super) fn plan_restore_file(
        &self,
        path: &RepoPath,
        rev: &Oid,
    ) -> Result<FileRestorePlan, EngineError> {
        let source = restore_source(path, rev, self.memory_tree_entry(rev, path)?)?;
        let status = self.status()?;
        let index = self.index_tree();
        // A folder in the worktree at the path (files on disk under it, as the `CliBackend`
        // sees with `lstat`): restoring the file would delete what is in it. Index entries
        // under the path whose files are gone from disk do not count.
        let mut prefix = path.as_bytes().to_vec();
        prefix.push(b'/');
        let under = |p: &&RepoPath| p.as_bytes().starts_with(&prefix);
        let in_the_way = self.worktree.keys().any(|p| under(&p))
            || index
                .keys()
                .filter(under)
                .any(|p| self.on_disk(p).is_some());
        if in_the_way {
            return Err(EngineError::NotAllowed(msg!(
                "engine-discard-in-the-way-git",
                files = format!("`{path}`"),
                n = 1
            )));
        }
        let index_mode = index.get(path).map(|e| e.0);
        let local = restore_local_state(
            &status,
            path,
            index_mode,
            self.on_disk(path).is_some(),
            true,
        )?;
        Ok(FileRestorePlan {
            path: path.clone(),
            rev: *rev,
            mode: source.mode,
            oid: source.oid,
            local,
        })
    }

    /// [`GitIndex::restore_file`](crate::GitIndex::restore_file). An error changes nothing.
    pub(super) fn restore_file_at(
        &mut self,
        plan: &FileRestorePlan,
    ) -> Result<FileRestoreOutcome, EngineError> {
        let now = self.plan_restore_file(&plan.path, &plan.rev)?;
        check_same_restore_plan(&now, plan)?;
        let path = &plan.path;
        let content = self.memory_blob_head(&plan.oid, u64::MAX)?;
        let backup = if plan.local.needs_backup() {
            if let Some(message) = &self.line_backup_failure {
                return Err(EngineError::Git {
                    command: "update-ref".to_owned(),
                    stderr: message.clone(),
                });
            }
            let current = self.on_disk(path).unwrap_or_default();
            let before = self.store_blob(current);
            let n = self.worktree_backups.len() + self.line_backups.len() + 1;
            let name = format!("{BACKUP_PREFIX}discard-{n}");
            self.line_backups.push((name.clone(), path.clone(), before));
            Some(name)
        } else {
            None
        };
        if self.index_tree().contains_key(path) {
            self.set_worktree_bytes(path, content);
        } else {
            self.worktree.insert(path.clone(), content);
            if !self.entries.iter().any(|e| e.path == *path) {
                self.entries.push(project_domain::StatusEntry {
                    path: path.clone(),
                    index: project_domain::Change::Untracked,
                    worktree: project_domain::Change::Untracked,
                    kind: EntryKind::Untracked,
                });
                self.entries
                    .sort_by(|a, b| entry_order(a).cmp(&entry_order(b)));
            }
        }
        Ok(FileRestoreOutcome {
            plan: now,
            backup,
            warnings: Vec::new(),
        })
    }
}
