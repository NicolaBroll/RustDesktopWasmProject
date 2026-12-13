//! Files at a revision on the [`CliBackend`] (S69; contract in `impl-docs/git/reading.md`,
//! "Files at a revision", and `impl-docs/git/discard.md`, "Restoring a file from a revision").
//!
//! Reads, per §5 (no lock, nothing written):
//!
//! - an entry: `git --literal-pathspecs ls-tree -z --long --full-tree --end-of-options <oid> --
//!   <path>` (not recursive: a folder is one entry); the entries of a folder: the same with
//!   `<path>/`; the root: without `--` and path (with `--literal-pathspecs`, a `--` followed by
//!   nothing lists nothing). Paths come back as bytes (`-z`);
//! - a blob: `git cat-file blob <oid>` (the id was read from the tree: hexadecimal), at most
//!   `max_bytes` of it read ([`Git::run_head`](crate::command::Git)); no `--filters`, no
//!   `--textconv`, so no smudge filter, no line-ending conversion, no Git LFS download.
//!
//! `file.restore`, in this order, and nothing is written if a step fails:
//!
//! 1. the entry at `rev` ([`restore_source`]); status without fsmonitor; the index (`ls-files -v
//!    -s`): a gitlink at the path or above it, or a path flagged `--assume-unchanged` /
//!    `--skip-worktree` (git does not look at the worktree, sparse checkout) → refused; every
//!    folder on the path a real folder and the path not a folder ([`CliBackend::check_real_dirs`]); what is
//!    on disk (`lstat`: a regular file or a link, read once; anything else is refused);
//! 2. [`restore_local_state`]: `clean` only if the status does not list the path **and** the
//!    bytes on disk are exactly those git would write from the index entry (`cat-file --filters
//!    --path=<path>`: a CRLF file with `core.autocrlf=input` is not clean, its bytes would be
//!    lost); the plan must be the confirmed one ([`check_same_restore_plan`]);
//! 3. backup when `modified`/`untracked`: the exact bytes (`hash-object -w --no-filters`) and
//!    mode (a link: its target, `120000`) in a commit with only the file (temporary index, fixed
//!    identity, never signed), held by a new ref `refs/project/backup/discard-...`; verified
//!    with `ls-tree`;
//! 4. last check: the folders again, and the file on disk still exactly the one read in 1
//!    (otherwise refused; the backup ref stays, harmless); then a saved file is removed: `git
//!    restore` skips a file whose index entry is up to date with the id it would write, even
//!    when the bytes on disk are not those it would write;
//! 5. `git --literal-pathspecs -c core.fsmonitor=false restore --source=<oid> --worktree
//!    --no-overlay -- <path>`: the worktree only, with the checkout filters of the path
//!    (`.gitattributes`, `core.autocrlf`, `filter.<driver>.smudge`). `git restore` does not take
//!    `--end-of-options` (it reads it as a path): the source is the resolved commit id, which
//!    cannot look like an option; the path goes after `--` and is literal. A failure names the
//!    backup, and the removed file is written back from the bytes read if nothing took its place;
//! 6. afterwards: the file on disk must be what git should have written (`cat-file --filters`
//!    of the blob, or the link target) and the index entry the one read in 1, otherwise a
//!    warning.

use super::CliBackend;
use crate::command::{failure, os_from_bytes};
use project_domain::{Oid, RepoPath};
use project_engine::{
    EngineError, FileRestoreOutcome, FileRestorePlan, Message, TreeEntry, check_same_restore_plan,
    restore_local_state, restore_source, restore_submodule_here,
};
use std::ffi::{OsStr, OsString};

const LINK: u32 = 0o120000;
const GITLINK: u32 = 0o160000;
const BACKUP_MESSAGE: &str = "project: backup of the file before file.restore";

/// What `file.restore` read before writing: the plan, the index entry (mode, id) and what is on
/// disk (mode, bytes).
struct Seen {
    plan: FileRestorePlan,
    index: Option<(u32, Oid)>,
    disk: Option<(u32, Vec<u8>)>,
}

impl CliBackend {
    /// `ls-tree --long` of `rev` at `path` (the root's entries if `None`; with `children` the
    /// entries of the folder `path`).
    fn ls_tree_long(
        &self,
        rev: &Oid,
        path: Option<&RepoPath>,
        children: bool,
    ) -> Result<Vec<TreeEntry>, EngineError> {
        let hex = rev.to_string();
        let args = [
            "--literal-pathspecs",
            "ls-tree",
            "-z",
            "--long",
            "--full-tree",
            "--end-of-options",
            &hex,
            "--",
        ];
        let os: Vec<OsString> = path
            .map(|p| {
                let mut bytes = p.as_bytes().to_vec();
                if children {
                    bytes.push(b'/');
                }
                os_from_bytes(&bytes)
            })
            .into_iter()
            .collect();
        let os: Vec<&OsStr> = os.iter().map(OsString::as_os_str).collect();
        // Without a path no `--`: `--literal-pathspecs ls-tree <tree> --` alone lists nothing.
        let args = if os.is_empty() {
            &args[..args.len() - 1]
        } else {
            &args[..]
        };
        let out = self.git.run_with_paths(Some(&self.workdir), args, &os)?;
        let mut entries = Vec::new();
        for record in out.split(|&b| b == 0).filter(|r| !r.is_empty()) {
            // `<mode> <type> <id> <size padded with spaces>\t<path>`
            let bad = || super::failure_text(&args[1..], record);
            let tab = record.iter().position(|&b| b == b'\t').ok_or_else(bad)?;
            let mut fields = record[..tab]
                .split(|&b| b == b' ')
                .filter(|f| !f.is_empty());
            let (Some(mode), Some(_), Some(oid), Some(size), None) = (
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
            ) else {
                return Err(bad());
            };
            let mode = std::str::from_utf8(mode)
                .ok()
                .and_then(|m| u32::from_str_radix(m, 8).ok())
                .ok_or_else(bad)?;
            let size = std::str::from_utf8(size).ok().and_then(|s| s.parse().ok());
            let path = RepoPath::from_bytes(&record[tab + 1..]);
            entries.push(TreeEntry::new(path, mode, Oid::from_hex(oid)?, size).ok_or_else(bad)?);
        }
        Ok(entries)
    }

    /// [`GitRead::tree_entry`](project_engine::GitRead::tree_entry).
    pub(super) fn tree_entry_at(
        &self,
        rev: &Oid,
        path: &RepoPath,
    ) -> Result<Option<TreeEntry>, EngineError> {
        Ok(self
            .ls_tree_long(rev, Some(path), false)?
            .into_iter()
            .find(|e| e.path == *path))
    }

    /// [`GitRead::tree`](project_engine::GitRead::tree).
    pub(super) fn tree_at_rev(
        &self,
        rev: &Oid,
        path: Option<&RepoPath>,
    ) -> Result<Vec<TreeEntry>, EngineError> {
        self.ls_tree_long(rev, path, true)
    }

    /// [`GitRead::blob_head`](project_engine::GitRead::blob_head).
    pub(super) fn read_blob_head(&self, oid: &Oid, max_bytes: u64) -> Result<Vec<u8>, EngineError> {
        let hex = oid.to_string();
        self.git
            .run_head(Some(&self.workdir), &["cat-file", "blob", &hex], max_bytes)
    }

    /// The git mode and bytes of what is at `path` (a link: `120000` and its target), `None` if
    /// nothing; a folder or a special file is refused.
    fn disk_entry(&self, path: &RepoPath) -> Result<Option<(u32, Vec<u8>)>, EngineError> {
        let full = self.worktree_path(path);
        let unreadable = |e: std::io::Error| {
            EngineError::NotAllowed(msg!(
                "engine-file-restore-unreadable",
                path = path,
                error = e
            ))
        };
        let meta = match std::fs::symlink_metadata(&full) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(unreadable(e)),
        };
        if meta.file_type().is_symlink() {
            let target = std::fs::read_link(&full).map_err(unreadable)?;
            return Ok(Some((LINK, super::discard::os_bytes(target.as_os_str()))));
        }
        if !meta.is_file() {
            return Err(EngineError::NotAllowed(msg!(
                "engine-file-restore-not-a-file",
                path = path
            )));
        }
        let bytes = std::fs::read(&full).map_err(unreadable)?;
        Ok(Some((super::clean::file_mode(&meta), bytes)))
    }

    /// True if `disk` is exactly what git writes for the entry `entry` at `path`.
    fn is_checkout_of(
        &self,
        path: &RepoPath,
        entry: &(u32, Oid),
        disk: &(u32, Vec<u8>),
    ) -> Result<bool, EngineError> {
        let (link, bytes) = self.checkout_bytes(path, entry)?;
        Ok(link == (disk.0 == LINK) && bytes == disk.1)
    }

    /// Step 1 and 2 of the module documentation.
    fn restore_seen(&self, path: &RepoPath, rev: &Oid) -> Result<Seen, EngineError> {
        let source = restore_source(path, rev, self.tree_entry_at(rev, path)?)?;
        let status = self.status_for_write()?;
        let listing = self.index_listing()?;
        let bytes = path.as_bytes();
        let above = bytes
            .iter()
            .enumerate()
            .filter(|(_, b)| **b == b'/')
            .map(|(i, _)| RepoPath::from_bytes(&bytes[..i]));
        for dir in above {
            if listing.get(&dir).is_some_and(|e| e.mode == GITLINK) {
                return Err(restore_submodule_here(path));
            }
        }
        let index = listing.get(path);
        if index.is_some_and(|e| e.tag.is_ascii_lowercase() || e.tag == b'S') {
            return Err(EngineError::NotAllowed(msg!(
                "engine-file-restore-hidden",
                path = path
            )));
        }
        let index = index.map(|e| (e.mode, e.oid));
        if index.is_some_and(|e| e.0 == GITLINK) {
            return Err(restore_submodule_here(path));
        }
        self.check_real_dirs(std::slice::from_ref(path))?;
        let disk = self.disk_entry(path)?;
        let same_as_index = match (&index, &disk) {
            (Some(entry), Some(disk)) => self.is_checkout_of(path, entry, disk)?,
            _ => true,
        };
        let local = restore_local_state(
            &status,
            path,
            index.map(|e| e.0),
            disk.is_some(),
            same_as_index,
        )?;
        Ok(Seen {
            plan: FileRestorePlan {
                path: path.clone(),
                rev: *rev,
                mode: source.mode,
                oid: source.oid,
                local,
            },
            index,
            disk,
        })
    }

    /// [`GitIndex::restore_file_plan`](project_engine::GitIndex::restore_file_plan).
    pub(super) fn plan_restore_file(
        &self,
        path: &RepoPath,
        rev: &Oid,
    ) -> Result<FileRestorePlan, EngineError> {
        Ok(self.restore_seen(path, rev)?.plan)
    }

    /// [`GitIndex::restore_file`](project_engine::GitIndex::restore_file).
    pub(super) fn restore_file_from(
        &mut self,
        confirmed: &FileRestorePlan,
    ) -> Result<FileRestoreOutcome, EngineError> {
        let path = &confirmed.path;
        let seen = self.restore_seen(path, &confirmed.rev)?;
        check_same_restore_plan(&seen.plan, confirmed)?;
        let plan = seen.plan;
        let backup = match (&seen.disk, plan.local.needs_backup()) {
            (Some((mode, bytes)), true) => Some(self.restore_backup(&plan, *mode, bytes)?),
            _ => None,
        };
        let with_backup = |err: EngineError| match &backup {
            None => err,
            Some(backup) => EngineError::GitWithReason {
                command: "restore".to_owned(),
                reason: msg!(
                    "engine-note-semicolon",
                    text = err.to_string(),
                    note = msg!("engine-file-restore-backup-saved", backup = backup)
                ),
            },
        };

        // Last check before writing: what is on disk is still what was read (and saved).
        self.check_real_dirs(std::slice::from_ref(path))
            .map_err(with_backup)?;
        if self.disk_entry(path).map_err(with_backup)? != seen.disk {
            return Err(with_backup(EngineError::NotAllowed(msg!(
                "engine-file-restore-moved",
                path = path
            ))));
        }
        let source = format!("--source={}", plan.rev);
        let args = [
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
            "restore",
            &source,
            "--worktree",
            "--no-overlay",
            "--",
        ];
        // The saved file is removed first: `git restore` skips a file whose index entry is
        // up to date and has the id it would write, even if the bytes on disk are not those it
        // would write (a `clean` filter that does not round-trip).
        if let (Some(_), Some(_)) = (&backup, &seen.disk) {
            std::fs::remove_file(self.worktree_path(path)).map_err(|e| {
                with_backup(EngineError::NotAllowed(msg!(
                    "engine-file-restore-unreadable",
                    path = path,
                    error = e
                )))
            })?;
        }
        let os = os_from_bytes(path.as_bytes());
        let out = self
            .git
            .output_with_paths(Some(&self.workdir), &args, &[os.as_os_str()]);
        let failed = match out {
            Ok(out) if out.status.success() => None,
            Ok(out) => Some(failure(&args, &out)),
            Err(e) => Some(e),
        };
        if let Some(err) = failed {
            // The file removed above goes back where nothing took its place (it is also in the
            // backup, which the error names).
            if let (Some(_), Some((mode, bytes))) = (&backup, &seen.disk)
                && matches!(self.disk_entry(path), Ok(None))
            {
                let _ = self.recreate(path, *mode, bytes);
            }
            return Err(with_backup(err));
        }

        let mut warnings = Vec::new();
        let written = self.disk_entry(path).ok().flatten();
        let as_expected = match &written {
            Some(disk) => self
                .is_checkout_of(path, &(plan.mode, plan.oid), disk)
                .unwrap_or(false),
            None => false,
        };
        if !as_expected {
            warnings.push(self.restore_note(
                msg!("engine-file-restore-not-as-expected", path = path),
                backup.as_deref(),
            ));
        }
        let index_now = self
            .index_listing()
            .ok()
            .map(|l| l.get(path).map(|e| (e.mode, e.oid)));
        if index_now != Some(seen.index) {
            warnings.push(msg!("engine-file-restore-index-moved", path = path));
        }
        Ok(FileRestoreOutcome {
            plan,
            backup,
            warnings,
        })
    }

    /// The exact bytes and mode of the file in a commit held by a new
    /// `refs/project/backup/discard-...` ref, verified.
    fn restore_backup(
        &self,
        plan: &FileRestorePlan,
        mode: u32,
        bytes: &[u8],
    ) -> Result<String, EngineError> {
        let path = &plan.path;
        let blob = self.hash_blob(bytes)?;
        let message = format!(
            "{BACKUP_MESSAGE}\n\nThe exact bytes and mode of the file before file.restore from \
             {} (`git show <commit>:<path>`):\n\n{path}\n",
            plan.rev
        );
        let commit = self.files_commit(&[(path.clone(), mode, blob)], &message, None)?;
        let backup = self.create_backup_ref("discard", &commit.to_string(), BACKUP_MESSAGE)?;
        let saved = self.ls_tree(&commit, std::slice::from_ref(path))?;
        if saved.get(path) != Some(&(mode, blob)) {
            return Err(EngineError::NotAllowed(msg!(
                "engine-file-restore-backup-incomplete",
                backup = backup,
                path = path
            )));
        }
        Ok(backup)
    }

    /// `note` and, if there is one, where the file before the restore is.
    fn restore_note(&self, note: Message, backup: Option<&str>) -> Message {
        match backup {
            None => note,
            Some(backup) => msg!(
                "engine-note-semicolon",
                text = note,
                note = msg!("engine-file-restore-backup-saved", backup = backup)
            ),
        }
    }
}
